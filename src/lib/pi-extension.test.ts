import { describe, expect, it, vi } from "vitest";

// The extension runs inside pi; only its pure parts and handlers are tested here.
vi.mock("typebox", () => ({
  Type: { Object: () => ({}), String: () => ({}), Optional: () => ({}), Integer: () => ({}) },
}));

// A runtime path, so the type checker doesn't follow it into pi's own types (not installed here).
const file = "../../src-tauri/agents/orangery-pi.ts";
const ext: {
  nameFromPrompt: (text: string) => string | null;
  parseTitle: (reply: string) => string | null;
  default: (pi: never) => void;
} = await import(/* @vite-ignore */ file);

type Handler = (event: Record<string, unknown>, ctx?: unknown) => Promise<unknown>;

function fakePi(name?: string) {
  const handlers: Record<string, Handler> = {};
  const pi = {
    name,
    on: (event: string, h: Handler) => void (handlers[event] = h),
    registerTool: () => {},
    getSessionName: () => pi.name,
    setSessionName: (n: string) => void (pi.name = n),
  };
  ext.default(pi as never);
  return {
    pi,
    input: (text: string, source = "interactive") => handlers.input({ type: "input", text, source }),
    agentEnd: (ctx: unknown, answer = "Here is what I found.") =>
      handlers.agent_end(
        { type: "agent_end", messages: [{ role: "assistant", content: [{ type: "text", text: answer }] }] },
        ctx,
      ),
  };
}

/** A pi context whose model answers `reply`. */
function ctxReplying(reply: string | Promise<never>) {
  const complete = vi.fn(async () => ({
    stopReason: "stop",
    content: [{ type: "text", text: await reply }],
  }));
  return { ctx: { model: { id: "m" }, modelRegistry: { complete, hasConfiguredAuth: () => true } }, complete };
}

const settle = () => new Promise((r) => setTimeout(r, 0));

describe("pi extension", () => {
  it("names from the first prompt, without filler", () => {
    expect(ext.nameFromPrompt("  fix the login bug\nand more")).toBe("Fix the login bug");
    expect(ext.nameFromPrompt("Hey, can you please find the file related to the login redirect")).toBe(
      "Find the file related to the login…",
    );
    expect(ext.nameFromPrompt("I'd like you to refactor the parser")).toBe("Refactor the parser");
    expect(ext.nameFromPrompt("please")).toBe("Please");
    expect(ext.nameFromPrompt("/name x")).toBeNull();
    expect(ext.nameFromPrompt("   ")).toBeNull();
  });

  it("reads a title out of the model's reply", () => {
    expect(ext.parseTitle('"Fix login redirect bug."\n\nExplanation…')).toBe("Fix login redirect bug");
    expect(ext.parseTitle("Title: **Editorconfig rules overview**")).toBe("Editorconfig rules overview");
    expect(ext.parseTitle("  ")).toBeNull();
    expect(ext.parseTitle("a very long title that goes on and on and on forever")).toMatch(/…$/);
  });

  it("names an unnamed session once, from typed input only", async () => {
    const { pi, input } = fakePi();
    await input("/model");
    await input("from an extension", "extension");
    expect(pi.name).toBeUndefined();
    expect(await input("Editors config file")).toEqual({ action: "continue" });
    expect(pi.name).toBe("Editors config file");
    await input("something else");
    expect(pi.name).toBe("Editors config file");
  });

  it("replaces the prompt's name with a generated title after the first answer, once", async () => {
    const { pi, input, agentEnd } = fakePi();
    await input("can you look at the editorconfig in this repo and tell me the rules");
    const { ctx, complete } = ctxReplying("Editorconfig rules overview");
    await agentEnd(ctx);
    await settle();
    expect(pi.name).toBe("Editorconfig rules overview");
    const [, request] = complete.mock.calls[0] as unknown as [unknown, { messages: { content: { text: string }[] }[] }];
    expect(request.messages[0].content[0].text).toContain("editorconfig in this repo");
    expect(request.messages[0].content[0].text).toContain("Here is what I found.");
    await agentEnd(ctx);
    expect(complete).toHaveBeenCalledTimes(1);
  });

  it("keeps a name the user set while the title was on its way", async () => {
    const { pi, input, agentEnd } = fakePi();
    await input("fix it");
    let answer!: (s: string) => void;
    const { ctx } = ctxReplying(new Promise<never>((r) => (answer = r as never)));
    await agentEnd(ctx);
    pi.setSessionName("mine");
    answer("Generated title");
    await settle();
    expect(pi.name).toBe("mine");
  });

  it("keeps the prompt's name when the request fails or there's no model", async () => {
    const { pi, input, agentEnd } = fakePi();
    await input("fix the flaky auth test");
    const ctx = {
      model: { id: "m" },
      modelRegistry: {
        complete: vi.fn(async () => Promise.reject(new Error("offline"))),
        hasConfiguredAuth: () => true,
      },
    };
    await agentEnd(ctx);
    await settle();
    expect(pi.name).toBe("Fix the flaky auth test");

    const other = fakePi();
    await other.input("another task");
    await other.agentEnd({ model: undefined, modelRegistry: { complete: vi.fn() } });
    expect(other.pi.name).toBe("Another task");
  });

  it("never names or titles a session the user named", async () => {
    const { pi, input, agentEnd } = fakePi("mine");
    await input("a prompt");
    const { ctx, complete } = ctxReplying("Title");
    await agentEnd(ctx);
    expect(pi.name).toBe("mine");
    expect(complete).not.toHaveBeenCalled();
  });

  it("loads even when pi's API changed: what fits keeps working", () => {
    const errors = vi.spyOn(console, "error").mockImplementation(() => {});
    try {
      // No session names, a registerTool that throws, and an `on` that rejects one event.
      const on = vi.fn((event: string) => {
        if (event === "agent_end") throw new Error("unknown event");
      });
      const pi = {
        on,
        registerTool: () => {
          throw new Error("changed");
        },
      };
      expect(() => ext.default(pi as never)).not.toThrow();
      expect(on).toHaveBeenCalledWith("input", expect.any(Function));
    } finally {
      errors.mockRestore();
    }
  });
});

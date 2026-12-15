import { describe, expect, it, vi } from "vitest";

// The extension runs inside pi; only its pure parts and handlers are tested here.
vi.mock("typebox", () => ({
  Type: { Object: () => ({}), String: () => ({}), Optional: () => ({}), Integer: () => ({}) },
}));

// A runtime path, so the type checker doesn't follow it into pi's own types (not installed here).
const file = "../../src-tauri/agents/orangery-pi.ts";
const ext: { nameFromPrompt: (text: string) => string | null; default: (pi: never) => void } = await import(
  /* @vite-ignore */ file
);

type Handler = (event: { type: "input"; text: string; source: string }) => Promise<unknown>;

function fakePi(name?: string) {
  const handlers: Record<string, Handler> = {};
  const pi = {
    name,
    on: (event: string, h: Handler) => void (handlers[event] = h),
    registerTool: () => {},
    getSessionName: () => pi.name,
    setSessionName: (n: string) => void (pi.name = n),
  };
  return { pi, input: (text: string, source = "interactive") => handlers.input({ type: "input", text, source }) };
}

describe("pi extension", () => {
  it("names a session from its first prompt", () => {
    expect(ext.nameFromPrompt("  fix the login bug\nand more")).toBe("fix the login bug");
    expect(ext.nameFromPrompt("what are the editorconfig rules in this repo, and do they apply to json?")).toBe(
      "what are the editorconfig rules in this…",
    );
    expect(ext.nameFromPrompt("/name x")).toBeNull();
    expect(ext.nameFromPrompt("   ")).toBeNull();
  });

  it("names an unnamed session once, from typed input only", async () => {
    const { pi, input } = fakePi();
    ext.default(pi as never);
    await input("/model", "interactive");
    expect(pi.name).toBeUndefined();
    await input("from an extension", "extension");
    expect(pi.name).toBeUndefined();
    expect(await input("Editors config file")).toEqual({ action: "continue" });
    expect(pi.name).toBe("Editors config file");
    await input("something else");
    expect(pi.name).toBe("Editors config file");
  });

  it("keeps a name the user gave", async () => {
    const { pi, input } = fakePi("mine");
    ext.default(pi as never);
    await input("a prompt");
    expect(pi.name).toBe("mine");
  });
});

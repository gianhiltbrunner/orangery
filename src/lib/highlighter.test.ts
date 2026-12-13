import { afterEach, describe, expect, it, vi } from "vitest";
import { handle } from "./highlight.worker";
import { InlineWorker } from "../test/inline-worker";

afterEach(() => {
  vi.unstubAllGlobals();
  vi.resetModules();
});

describe("highlight worker", () => {
  it("highlights known languages and leaves the rest", async () => {
    const r = await handle({ id: 1, path: "/r/a.ts", code: "const a = 1;" });
    expect(r).toMatchObject({ id: 1 });
    expect(r.html).toContain("shiki");
    expect((await handle({ id: 2, path: "/r/a.unknownext", code: "x" })).html).toBeNull();
  });

  it("highlights code blocks, empty for blocks without a language", async () => {
    const r = await handle({ id: 3, blocks: [{ code: "let x = 1", lang: "js" }, { code: "plain", lang: "" }] });
    expect(r.htmls![0]).toContain("shiki");
    expect(r.htmls![1]).toBe("");
  });

  it("reports failures instead of throwing", async () => {
    const bad = { id: 4, path: null } as unknown as Parameters<typeof handle>[0];
    expect((await handle(bad)).error).toBeTruthy();
  });
});

describe("highlighter", () => {
  it("routes answers back to each request", async () => {
    vi.stubGlobal("Worker", InlineWorker);
    const { highlightBlocks, highlightFile } = await import("./highlighter");
    const [a, b, blocks] = await Promise.all([
      highlightFile("/r/a.ts", "const a = 1;"),
      highlightFile("/r/b.unknownext", "b"),
      highlightBlocks([{ code: "x", lang: "" }]),
    ]);
    expect(a).toContain("shiki");
    expect(b).toBeNull();
    expect(blocks).toEqual([""]);
  });

  it("rejects on worker errors and starts a new worker after a crash", async () => {
    const made: Crashing[] = [];
    class Crashing extends InlineWorker {
      constructor() {
        super();
        made.push(this);
      }
      postMessage(data: Parameters<InlineWorker["postMessage"]>[0]) {
        if (made.length === 1) queueMicrotask(() => this.onerror?.(new Event("error")));
        else this.onmessage?.({ data: { id: data.id, error: "boom" } } as MessageEvent);
      }
    }
    vi.stubGlobal("Worker", Crashing);
    const { highlightFile } = await import("./highlighter");
    await expect(highlightFile("/r/a.ts", "x")).rejects.toThrow("highlight worker failed");
    await expect(highlightFile("/r/a.ts", "x")).rejects.toThrow("boom");
    expect(made).toHaveLength(2);
  });
});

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
    const r = await handle({
      id: 3,
      blocks: [
        { code: "let x = 1", lang: "js" },
        { code: "plain", lang: "" },
      ],
    });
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
    expect(await highlightFile("/r/a.ts", "const a = 1;")).toContain("shiki");
    expect(await highlightFile("/r/b.unknownext", "b")).toBeNull();
    expect(await highlightBlocks([{ code: "x", lang: "" }])).toEqual([""]);
  });

  it("runs one job at a time and lets a new request replace the waiting one", async () => {
    const posted: string[] = [];
    class Counting extends InlineWorker {
      postMessage(data: Parameters<InlineWorker["postMessage"]>[0]) {
        posted.push("path" in data ? data.code : "blocks");
        super.postMessage(data);
      }
    }
    vi.stubGlobal("Worker", Counting);
    const { highlightFile, Superseded } = await import("./highlighter");
    const first = highlightFile("/r/a.ts", "one");
    const second = highlightFile("/r/a.ts", "two");
    const third = highlightFile("/r/a.ts", "three");
    await expect(second).rejects.toBeInstanceOf(Superseded);
    expect(await first).toContain("one");
    expect(await third).toContain("three");
    expect(posted).toEqual(["one", "three"]);
  });

  it("warms the worker only when it is idle", async () => {
    let made = 0;
    class Made extends InlineWorker {
      constructor() {
        super();
        made++;
      }
    }
    vi.stubGlobal("Worker", Made);
    const { warm, highlightFile } = await import("./highlighter");
    warm();
    warm();
    expect(made).toBe(1);
    expect(await highlightFile("/r/a.ts", "x")).toContain("shiki");
    expect(made).toBe(1);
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

describe("highlighting output and reuse", () => {
  it("uses short token classes instead of inline styles, with their CSS", async () => {
    const r = await handle({ id: 5, path: "/r/a.ts", code: "export const a: string = 'x'; // note" });
    // Token spans carry a class; only the <pre> keeps its inline background.
    expect(r.html).not.toMatch(/<span style=/);
    expect(r.html).toMatch(/<span class="s[0-9a-z]+"/);
    expect(r.css).toMatch(/\.shiki \.s[0-9a-z]+\{color:#[0-9A-Fa-f]{6};--shiki-dark:#[0-9A-Fa-f]{6}/);
  });

  it("applies the class CSS to the page, in one style element", async () => {
    const styles: { textContent: string; dataset: Record<string, string> }[] = [];
    vi.stubGlobal("document", {
      createElement: () => ({ textContent: "", dataset: {} }),
      head: { append: (el: (typeof styles)[number]) => styles.push(el) },
    });
    vi.stubGlobal("Worker", InlineWorker);
    const { highlightFile } = await import("./highlighter");
    await highlightFile("/r/c.ts", "let c = 1;");
    await highlightFile("/r/d.ts", "const d = 'x';");
    expect(styles).toHaveLength(1);
    expect(styles[0].textContent).toMatch(/\.shiki \.s/);
  });

  it("remembers a file's highlighted text, so showing it again needs no worker", async () => {
    const posted: string[] = [];
    class Counting extends InlineWorker {
      postMessage(data: Parameters<InlineWorker["postMessage"]>[0]) {
        posted.push("path" in data ? data.code : "blocks");
        super.postMessage(data);
      }
    }
    vi.stubGlobal("Worker", Counting);
    const { cachedFile, highlightFile } = await import("./highlighter");
    expect(cachedFile("/r/a.ts", "let a = 1;")).toBeUndefined();
    const html = await highlightFile("/r/a.ts", "let a = 1;");
    expect(cachedFile("/r/a.ts", "let a = 1;")).toBe(html);
    expect(await highlightFile("/r/a.ts", "let a = 1;")).toBe(html);
    // Another version of the file is highlighted anew.
    expect(cachedFile("/r/a.ts", "let a = 2;")).toBeUndefined();
    expect(posted).toEqual(["let a = 1;"]);
  });
});

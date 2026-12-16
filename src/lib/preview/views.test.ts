// @vitest-environment happy-dom
import { clearMocks, mockConvertFileSrc, mockIPC } from "@tauri-apps/api/mocks";
import { cleanup, fireEvent, render, screen } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { git } from "../git-status.svelte";
import type { DiffLine, FileDiff } from "../ipc";
import CodeView from "./CodeView.svelte";
import DiffView from "./DiffView.svelte";
import ImageView from "./ImageView.svelte";
import MarkdownView from "./MarkdownView.svelte";
import { InlineWorker, installInlineWorker } from "../../test/inline-worker";
import { Changes } from "../changes.svelte";

installInlineWorker();

let diffs: Record<string, FileDiff | string>;

beforeEach(() => {
  diffs = {};
  mockConvertFileSrc("macos");
  mockIPC((cmd, args) => {
    if (cmd !== "file_diff") return;
    const d = diffs[(args as { path: string }).path];
    if (typeof d === "string") throw d;
    return d;
  });
  Element.prototype.scrollIntoView = vi.fn();
  Element.prototype.scrollTo = vi.fn();
});

afterEach(() => {
  cleanup();
  clearMocks();
});

const diff = (extra: Partial<FileDiff> = {}): FileDiff => ({
  status: "modified",
  oldPath: null,
  binary: false,
  tooLarge: false,
  added: 1,
  removed: 1,
  hunks: [],
  ...extra,
});

describe("DiffView", () => {
  it("renders hunks with line numbers and signs", async () => {
    diffs["/r/a.ts"] = diff({
      oldPath: "/r/old.ts",
      status: "renamed",
      hunks: [
        {
          oldStart: 1,
          oldLines: 2,
          newStart: 1,
          newLines: 2,
          lines: [
            { kind: "context", old: 1, new: 1, text: "keep" },
            { kind: "removed", old: 2, new: null, text: "before" },
            { kind: "added", old: null, new: 2, text: "after" },
          ],
        },
      ],
    });
    const { container } = render(DiffView, { root: "/r", path: "/r/a.ts", version: 0 });
    await screen.findByText("@@ -1,2 +1,2 @@");
    expect(screen.getByText("from old.ts")).toBeTruthy();
    expect(screen.getByText("+1")).toBeTruthy();
    expect(screen.getByText("−1")).toBeTruthy();
    const rows = [...container.querySelectorAll("tr:not(.hunk)")].map((tr) =>
      [...tr.querySelectorAll("td")].map((td) => td.textContent),
    );
    expect(rows).toEqual([
      ["1", "1", "  keep"],
      ["2", "", "- before"],
      ["", "2", "+ after"],
    ]);
  });

  it("caps rendered rows and says how many are hidden", async () => {
    const lines = (n: number): DiffLine[] =>
      Array.from({ length: n }, (_, i) => ({ kind: "added", old: null, new: i + 1, text: `l${i}` }));
    diffs["/r/big.ts"] = diff({
      hunks: [
        { oldStart: 0, oldLines: 0, newStart: 1, newLines: 4990, lines: lines(4990) },
        { oldStart: 0, oldLines: 0, newStart: 6000, newLines: 20, lines: lines(20) },
        { oldStart: 0, oldLines: 0, newStart: 9000, newLines: 5, lines: lines(5) },
      ],
    });
    const { container } = render(DiffView, { root: "/r", path: "/r/big.ts", version: 0 });
    await screen.findByText("10 more lines not shown.");
    expect(container.querySelectorAll("tr:not(.hunk)")).toHaveLength(5000);
    expect(container.querySelectorAll("tbody")).toHaveLength(2);
  });

  it("explains unchanged, binary, too large and empty diffs, and errors", async () => {
    diffs["/r/a"] = diff({ status: null });
    diffs["/r/b"] = diff({ binary: true });
    diffs["/r/c"] = diff({ tooLarge: true });
    diffs["/r/d"] = diff();
    diffs["/r/e"] = "not a git repository";
    const { rerender } = render(DiffView, { root: "/r", path: "/r/a", version: 0 });
    await screen.findByText("No uncommitted changes.");
    await rerender({ path: "/r/b" });
    await screen.findByText("Binary file, not diffed.");
    expect(screen.queryByText("+1")).toBeNull();
    await rerender({ path: "/r/c" });
    await screen.findByText("File too large to diff (over 2 MB).");
    await rerender({ path: "/r/d" });
    await screen.findByText("No line changes.");
    await rerender({ path: "/r/e" });
    await screen.findByText("not a git repository");
  });

  it("reloads after a git refresh", async () => {
    diffs["/r/a"] = diff();
    render(DiffView, { root: "/r", path: "/r/a", version: 0 });
    await screen.findByText("No line changes.");
    diffs["/r/a"] = diff({ status: null });
    git.tick++;
    await screen.findByText("No uncommitted changes.");
  });
});

describe("CodeView", () => {
  it("shows plain text, then highlighted lines with the requested range marked", async () => {
    const text = "const a = 1;\nconst b = 2;\nconst c = 3;\n";
    const { container, rerender } = render(CodeView, { path: "/r/a.ts", text, lines: { start: 2, end: 3 } });
    expect(container.querySelector("pre.plain")!.textContent).toBe(text);
    // Plain text scrolls its .scroll-host ancestor; there is none here.
    expect(Element.prototype.scrollTo).not.toHaveBeenCalled();
    await vi.waitFor(() => expect(container.querySelector(".shiki")).not.toBeNull());
    const hl = () => [...container.querySelectorAll(".line")].map((l) => l.classList.contains("hl"));
    expect(hl().slice(0, 3)).toEqual([false, true, true]);
    expect(Element.prototype.scrollIntoView).toHaveBeenCalledWith({ block: "center" });
    await rerender({ lines: null });
    expect(hl().slice(0, 3)).toEqual([false, false, false]);
  });

  it("leaves unknown languages and very large files as plain text", async () => {
    const host = document.createElement("div");
    host.className = "scroll-host";
    document.body.append(host);
    const { container, rerender } = render(CodeView, {
      target: host,
      props: { path: "/r/notes.unknownext", text: "a\nb", lines: { start: 10, end: 10 } },
    });
    expect(Element.prototype.scrollTo).toHaveBeenCalledWith({ top: 5 * 19 });
    await new Promise((r) => setTimeout(r, 20));
    expect(container.querySelector(".shiki")).toBeNull();
    await rerender({ path: "/r/big.ts", text: "x".repeat(100 * 1024 + 1) });
    await new Promise((r) => setTimeout(r, 20));
    expect(container.querySelector(".shiki")).toBeNull();
    expect(container.querySelector("pre.plain")).not.toBeNull();
  });
});

describe("MarkdownView", () => {
  async function md(text: string, path = "/r/docs/README.md") {
    const onopen = vi.fn();
    const r = render(MarkdownView, { path, text, onopen });
    await vi.waitFor(() => expect(r.container.querySelector("article")!.innerHTML).not.toBe(""));
    return { onopen, ...r };
  }

  it("renders markdown without raw HTML", async () => {
    const { container } = await md("# Title\n\n<script>alert(1)</script>\n\nhttps://example.com");
    expect(container.querySelector("h1")!.textContent).toBe("Title");
    expect(container.querySelector("script")).toBeNull();
    expect(container.querySelector("a")!.getAttribute("href")).toBe("https://example.com");
  });

  it("highlights fenced code", async () => {
    const { container } = await md("```ts\nconst a = 1;\n```\n\n```\nplain\n```");
    await vi.waitFor(() => expect(container.querySelector(".shiki")).not.toBeNull());
    expect(container.textContent).toContain("plain");
  });

  it("reuses highlighted code blocks when only the prose changes", async () => {
    const { container, rerender } = await md("# A\n\n```ts\nconst a = 1;\n```");
    await vi.waitFor(() => expect(container.querySelector(".shiki")).not.toBeNull());
    const posted = vi.spyOn(InlineWorker.prototype, "postMessage");
    const seen: string[] = [];
    const observer = new MutationObserver(() => seen.push(container.querySelector("article")!.innerHTML));
    observer.observe(container.querySelector("article")!, { childList: true, subtree: true });
    await rerender({ text: "# B\n\n```ts\nconst a = 1;\n```" });
    await vi.waitFor(() => expect(container.querySelector("h1")!.textContent).toBe("B"));
    await new Promise((r) => setTimeout(r, 20));
    observer.disconnect();
    expect(posted).not.toHaveBeenCalled();
    // Rendered once, highlighted: no plain intermediate.
    expect(seen.every((h) => h.includes("shiki"))).toBe(true);
    posted.mockRestore();
  });

  it("keeps loaded images across edits and reloads only images whose file changed", async () => {
    const changes = new Changes();
    const onopen = vi.fn();
    const r = render(MarkdownView, { path: "/r/README.md", text: "one ![a](a.png) ![b](b.png)", onopen, changes });
    await vi.waitFor(() => expect(r.container.querySelectorAll("img")).toHaveLength(2));
    const [a, b] = r.container.querySelectorAll("img");
    await r.rerender({ text: "two ![a](a.png) ![b](b.png)" });
    await vi.waitFor(() => expect(r.container.textContent).toContain("two"));
    const after = r.container.querySelectorAll("img");
    expect(after[0]).toBe(a);
    expect(after[1]).toBe(b);
    changes.apply(["/r/b.png"]);
    await vi.waitFor(() => expect(b.getAttribute("src")).toMatch(/\?v=1$/));
    expect(a.getAttribute("src")).not.toContain("?v=");
    // Later renders keep the new version.
    await r.rerender({ text: "three ![a](a.png) ![b](b.png)" });
    await vi.waitFor(() => expect(r.container.textContent).toContain("three"));
    expect(r.container.querySelectorAll("img")[1].getAttribute("src")).toMatch(/\?v=1$/);
  });

  it("serves relative images through pwfile:// and leaves external ones", async () => {
    const { container } = await md("![a](../img/a%20b.png#x) ![b](https://example.com/b.png)");
    const srcs = [...container.querySelectorAll("img")].map((i) => i.getAttribute("src"));
    expect(srcs).toEqual([`pwfile://localhost/${encodeURIComponent("/r/img/a b.png")}`, "https://example.com/b.png"]);
  });

  it("opens relative links in the preview and never navigates", async () => {
    const { container, onopen } = await md(
      "[rel](../src/a%20b.ts#L3) [ext](https://example.com) [anchor](#top) [proto](//cdn.example.com/x)",
    );
    const links = [...container.querySelectorAll("a")];
    const clicks = links.map((a) => {
      const e = new MouseEvent("click", { bubbles: true, cancelable: true });
      a.dispatchEvent(e);
      return e.defaultPrevented;
    });
    expect(clicks).toEqual([true, true, true, true]);
    expect(onopen.mock.calls).toEqual([["/r/src/a b.ts"]]);
    // Clicks outside links are ignored.
    await fireEvent.click(container.querySelector("article")!);
    expect(onopen).toHaveBeenCalledOnce();
  });
});

describe("ImageView", () => {
  it("loads through pwfile:// with a version, toggles actual size, and reports failures", async () => {
    const { container, rerender } = render(ImageView, { path: "/r/a.png", version: 2 });
    const img = () => container.querySelector("img")!;
    expect(img().getAttribute("src")).toBe(`pwfile://localhost/${encodeURIComponent("/r/a.png")}?v=2`);
    await fireEvent.click(img());
    expect(container.querySelector(".stage")!.classList.contains("actual")).toBe(true);
    await fireEvent.error(img());
    expect(screen.getByText("Could not load image.")).toBeTruthy();
    // A new version tries again.
    await rerender({ version: 3 });
    expect(img().getAttribute("src")).toMatch(/\?v=3$/);
  });
});

describe("MarkdownView: acting in place", () => {
  const src = "# Q\n\n- [ ] Ship it?\n- [x] Tested\n\n1. Which colour?\n";
  async function md(props: Record<string, unknown> = {}) {
    const onopen = vi.fn();
    const r = render(MarkdownView, { path: "/r/q.md", text: src, onopen, ...props });
    await vi.waitFor(() => expect(r.container.querySelectorAll("input.task")).toHaveLength(2));
    return r;
  }

  it("ticks a task through ontask with its source line", async () => {
    const ontask = vi.fn();
    const { container } = await md({ ontask });
    const [ship, tested] = container.querySelectorAll<HTMLInputElement>("input.task");
    expect([ship.checked, tested.checked]).toEqual([false, true]);
    await fireEvent.click(ship);
    expect(ontask).toHaveBeenCalledWith(2, true);
    await fireEvent.click(tested);
    expect(ontask).toHaveBeenLastCalledWith(3, false);
  });

  it("keeps checkboxes read-only without ontask", async () => {
    const { container } = await md();
    expect(container.querySelector<HTMLInputElement>("input.task")!.disabled).toBe(true);
  });

  it("edits a block in place: Enter saves its lines, Escape cancels", async () => {
    const onedit = vi.fn();
    const { container } = await md({ onedit });
    const item = container.querySelector<HTMLElement>("ol li")!;
    await fireEvent.dblClick(item);
    const field = container.querySelector<HTMLTextAreaElement>("textarea.block-edit")!;
    expect(field.value).toBe("1. Which colour?");
    // Inside its list item, so the list keeps its numbering.
    expect(field.parentElement!.parentElement).toBe(item);
    // In a box with a hint of its keys, gone once the edit ends.
    expect(item.querySelector(".block-edit-hint")!.textContent).toContain("Esc cancels");
    field.value = "1. Which colour?\n   > Orange";
    await fireEvent.keyDown(field, { key: "Enter" });
    expect(onedit).toHaveBeenCalledWith(5, 6, "1. Which colour?\n   > Orange");
    expect(container.querySelector("textarea, .block-edit-box")).toBeNull();

    await fireEvent.dblClick(container.querySelector<HTMLElement>("h1")!);
    const heading = container.querySelector<HTMLTextAreaElement>("textarea.block-edit")!;
    heading.value = "# Changed";
    await fireEvent.keyDown(heading, { key: "Escape" });
    expect(onedit).toHaveBeenCalledTimes(1);
    expect(container.querySelector("h1")!.textContent).toBe("Q");
    expect(container.querySelector(".block-edit-box")).toBeNull();
  });

  it("isn't editable without onedit", async () => {
    const { container } = await md();
    await fireEvent.dblClick(container.querySelector<HTMLElement>("ol li")!);
    expect(container.querySelector("textarea")).toBeNull();
  });
});

// @vitest-environment happy-dom
import { afterEach, describe, expect, it } from "vitest";
import { selectedLines } from "./selection";

/** Shiki-style markup: one `.line` span per line, "\n" text nodes between them. */
function shiki(lines: string[]) {
  const root = document.createElement("div");
  root.innerHTML = `<pre class="shiki"><code>${lines
    .map((l) => `<span class="line"><span>${l}</span></span>`)
    .join("\n")}</code></pre>`;
  document.body.append(root);
  const code = root.querySelector("code")!;
  const line = (i: number) => root.querySelectorAll(".line")[i];
  const text = (i: number) => line(i).firstChild!.firstChild as Text;
  /** The "\n" text node after line i. */
  const gap = (i: number) => line(i).nextSibling as Text;
  return { root, code, line, text, gap };
}

function select(startNode: Node, startOffset: number, endNode: Node, endOffset: number) {
  const range = document.createRange();
  range.setStart(startNode, startOffset);
  range.setEnd(endNode, endOffset);
  const sel = getSelection()!;
  sel.removeAllRanges();
  sel.addRange(range);
}

afterEach(() => {
  getSelection()?.removeAllRanges();
  document.body.innerHTML = "";
});

describe("selectedLines with Shiki markup", () => {
  it("returns the line of a selection inside one line", () => {
    const { root, text } = shiki(["alpha", "beta", "gamma"]);
    select(text(1), 1, text(1), 3);
    expect(selectedLines(root)).toEqual({ start: 2, end: 2, text: "et" });
  });

  it("spans several lines", () => {
    const { root, text } = shiki(["alpha", "beta", "gamma"]);
    select(text(0), 2, text(2), 2);
    expect(selectedLines(root)).toMatchObject({ start: 1, end: 3 });
  });

  it("starts on the newline between lines at the following line", () => {
    const { root, text, gap } = shiki(["alpha", "beta", "gamma"]);
    select(gap(0), 0, text(2), 3);
    expect(selectedLines(root)).toMatchObject({ start: 2, end: 3 });
  });

  it("ends on the newline between lines at the preceding line", () => {
    const { root, text, gap } = shiki(["alpha", "beta", "gamma"]);
    select(text(0), 1, gap(1), 1);
    expect(selectedLines(root)).toMatchObject({ start: 1, end: 2 });
  });

  it("does not include a line the selection ends at the very start of", () => {
    const { root, text } = shiki(["alpha", "beta", "gamma"]);
    select(text(0), 0, text(2), 0);
    expect(selectedLines(root)).toMatchObject({ start: 1, end: 2 });
  });

  it("resolves element containers through their child at the offset", () => {
    const { root, code, text } = shiki(["alpha", "beta", "gamma"]);
    // Offset 2 in <code> is the second .line (children: line, "\n", line, ...).
    select(code, 2, text(2), 1);
    expect(selectedLines(root)).toMatchObject({ start: 2, end: 3 });
  });

  it("returns null when a boundary can't be matched to a line", () => {
    const { root, code, text } = shiki(["alpha", "beta"]);
    const tail = document.createTextNode("trailing");
    code.append(tail);
    select(tail, 1, tail, 4);
    expect(selectedLines(root)).toBeNull();
    // End before any line: walking back finds nothing.
    const head = document.createTextNode("lead");
    code.prepend(head);
    select(head, 0, head, 2);
    expect(selectedLines(root)).toBeNull();
    select(text(0), 0, text(0), 2);
    expect(selectedLines(root)).toMatchObject({ start: 1, end: 1 });
  });
});

describe("selectedLines with a plain <pre>", () => {
  function plain(text: string) {
    const root = document.createElement("div");
    const pre = document.createElement("pre");
    pre.textContent = text;
    root.append(pre);
    document.body.append(root);
    return { root, pre, node: pre.firstChild as Text };
  }

  it("counts lines before and inside the selection", () => {
    const { root, node } = plain("a\nb\nc\nd");
    select(node, 2, node, 5);
    expect(selectedLines(root)).toEqual({ start: 2, end: 3, text: "b\nc" });
  });

  it("ignores a trailing newline", () => {
    const { root, node } = plain("a\nb\nc");
    select(node, 2, node, 4);
    expect(selectedLines(root)).toMatchObject({ start: 2, end: 2 });
  });

  it("returns null when the selection starts outside the <pre>", () => {
    const { root, pre, node } = plain("a\nb");
    const before = document.createElement("span");
    before.textContent = "x";
    root.insertBefore(before, pre);
    select(before.firstChild!, 0, node, 1);
    expect(selectedLines(root)).toBeNull();
  });

  it("returns null without a <pre>", () => {
    const root = document.createElement("div");
    root.textContent = "hello";
    document.body.append(root);
    select(root.firstChild!, 0, root.firstChild!, 3);
    expect(selectedLines(root)).toBeNull();
  });
});

describe("selectedLines without a usable selection", () => {
  it("returns null with no selection, a collapsed one, or one outside the root", () => {
    const { root, text } = shiki(["alpha", "beta"]);
    getSelection()!.removeAllRanges();
    expect(selectedLines(root)).toBeNull();
    select(text(0), 2, text(0), 2);
    expect(selectedLines(root)).toBeNull();
    const outside = document.createElement("p");
    outside.textContent = "elsewhere";
    document.body.append(outside);
    select(outside.firstChild!, 0, outside.firstChild!, 4);
    expect(selectedLines(root)).toBeNull();
  });
});

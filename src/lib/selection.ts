/**
 * 1-based inclusive line range of the current selection inside a code preview
 * (`root`), or null if nothing is selected there. Handles Shiki output (one
 * `.line` span per line) and the plain `<pre>` used before highlighting.
 */
export function selectedLines(root: Element): { start: number; end: number; text: string } | null {
  const sel = getSelection();
  if (!sel || sel.rangeCount === 0 || sel.isCollapsed) return null;
  const range = sel.getRangeAt(0);
  if (!root.contains(range.commonAncestorContainer)) return null;
  const text = sel.toString();

  const lines = [...root.querySelectorAll(".line")];
  if (lines.length) {
    const [start] = lineIndex(lines, range.startContainer, range.startOffset, false);
    let [end, inLine] = lineIndex(lines, range.endContainer, range.endOffset, true);
    if (start < 0 || end < 0) return null;
    // A selection ending at the very start of a line doesn't include it. (An
    // end between lines already resolved to the line before.)
    if (end > start && inLine && range.toString().endsWith("\n")) end--;
    return { start: start + 1, end: end + 1, text };
  }

  const pre = root.querySelector("pre");
  if (!pre || !pre.contains(range.startContainer)) return null;
  const before = document.createRange();
  before.setStart(pre, 0);
  before.setEnd(range.startContainer, range.startOffset);
  const start = before.toString().split("\n").length;
  const span = range.toString().replace(/\n$/, "").split("\n").length;
  return { start, end: start + span - 1, text };
}

/** Index of the line at a range boundary, and whether the boundary is inside that line. */
function lineIndex(lines: Element[], node: Node, offset: number, isEnd: boolean): [number, boolean] {
  let el: Node | null = node.nodeType === Node.ELEMENT_NODE ? (node.childNodes[offset] ?? node) : node;
  const line = (el instanceof Element ? el : el?.parentElement)?.closest(".line");
  if (line) return [lines.indexOf(line), true];
  // Between lines (on the "\n" text node Shiki puts between them): use the
  // neighbouring line in the direction of the selection.
  while (el && !(el instanceof Element && el.classList.contains("line"))) {
    el = isEnd ? el.previousSibling : el.nextSibling;
  }
  return [el ? lines.indexOf(el as Element) : -1, false];
}

/**
 * `text` without C0/C1 control characters or DEL: typed into a terminal, a
 * CR/LF or escape sequence (e.g. in a file name) could run commands.
 */
export function stripControls(text: string) {
  // eslint-disable-next-line no-control-regex -- matching control characters is the point
  return text.replace(/[\x00-\x1f\x7f-\x9f]/g, "");
}

/** `@path#L3-5` style mention, relative to `folder` when inside it. */
export function mention(path: string, folder: string | null, start?: number | null, end?: number | null) {
  const sep = path.includes("\\") && !path.includes("/") ? "\\" : "/";
  const rel = stripControls(folder && path.startsWith(folder + sep) ? path.slice(folder.length + 1) : path);
  // Paths with spaces would end the mention early.
  const shown = /\s/.test(rel) ? `"${rel}"` : rel;
  if (!start) return `@${shown}`;
  return start === end || !end ? `@${shown}#L${start}` : `@${shown}#L${start}-${end}`;
}

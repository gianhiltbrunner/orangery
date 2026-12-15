// Acting on a rendered Markdown file without leaving the preview, in plain
// GitHub Flavored Markdown (nothing in the file is Orangery's own):
//
// - Task lists (`- [ ]`, `- [x]`) render as checkboxes; ticking one changes
//   that one character in the source, as on GitHub.
// - A block (paragraph, list item, heading, quote) can be edited in place:
//   its source lines are swapped for the edited text, the rest of the file
//   stays byte for byte.
//
// Rendering tags elements with the source lines they come from (markdown-it
// knows them); the edits below work on those lines.
import type { StateCore, Token } from "markdown-it";

/** The part of a markdown-it instance the plugin uses. */
type Md = { core: { ruler: { push(name: string, rule: (state: StateCore) => void): void } } };

/** `[ ]` / `[x]` / `[X]` at the start of a list item's text (GFM task list item). */
const TASK = /^\[([ xX])\][ \t]/;

/** The lines `[start, end)` of a block, as `data-lines="start-end"`. */
const lineAttr = (map: [number, number]) => `${map[0]}-${map[1]}`;

/**
 * Renders task list items as checkboxes (`data-task-line`: the item's line)
 * and tags blocks with their source lines (`data-lines`) for editing in place.
 * A list item is tagged with its own text's lines (its first paragraph), not
 * its nested items', which can be edited on their own.
 */
export const editablePlugin = (md: Md) => {
  md.core.ruler.push("orangery_editable", (state) => {
    const tokens = state.tokens;
    for (let i = 0; i < tokens.length; i++) {
      const t = tokens[i];
      if (!t.map || t.nesting !== 1) continue;
      if (t.type === "list_item_open") {
        const para = tokens[i + 1]?.type === "paragraph_open" ? tokens[i + 1] : null;
        if (para?.map) t.attrSet("data-lines", lineAttr(para.map as [number, number]));
        const inline = para ? tokens[i + 2] : null;
        if (inline?.type === "inline") task(state, t, inline);
      } else if (t.type === "paragraph_open" && !t.hidden && tokens[i - 1]?.type !== "list_item_open") {
        t.attrSet("data-lines", lineAttr(t.map as [number, number]));
      } else if (t.type === "heading_open") {
        t.attrSet("data-lines", lineAttr(t.map as [number, number]));
      }
    }
  });
};

function task(state: StateCore, item: Token, inline: Token) {
  const first = inline.children?.[0];
  const m = first?.type === "text" ? TASK.exec(first.content) : null;
  if (!m || !first || !item.map) return;
  first.content = first.content.slice(m[0].length);
  const box = new state.Token("html_inline", "", 0);
  // Built here, from a number and a boolean: no file text goes into it.
  box.content = `<input type="checkbox" class="task" data-task-line="${item.map[0]}"${m[1] === " " ? "" : " checked"}> `;
  inline.children!.unshift(box);
  item.attrJoin("class", "task-item");
}

/** Splits text into lines, each with its own line ending (kept as it was). */
function splitLines(text: string) {
  return text.match(/[^\n]*\n|[^\n]+$/g) ?? [];
}

/** Item text of `line` with its checkbox set to `checked`; null if that line isn't a task item. */
export function toggleTask(text: string, line: number, checked: boolean): string | null {
  const lines = splitLines(text);
  const current = lines[line];
  const m = current && /^(\s*(?:>\s*)*(?:[-*+]|\d+[.)])[ \t]+)\[([ xX])\](?=[ \t])/.exec(current);
  if (!m) return null;
  lines[line] = m[1] + (checked ? "[x]" : "[ ]") + current.slice(m[0].length);
  return lines.join("");
}

/** The source of lines `[start, end)`, without the last line's ending. */
export function sourceLines(text: string, start: number, end: number): string {
  return splitLines(text)
    .slice(start, end)
    .join("")
    .replace(/\r?\n$/, "");
}

/**
 * `text` with lines `[start, end)` replaced by `replacement`, written with the
 * file's own line ending (CRLF stays CRLF). Null if the range isn't there.
 */
export function replaceLines(text: string, start: number, end: number, replacement: string): string | null {
  const lines = splitLines(text);
  if (start < 0 || end > lines.length || start >= end) return null;
  const eol = /\r\n/.test(text) ? "\r\n" : "\n";
  const lastHadEnding = /\n$/.test(lines[end - 1]);
  const body = replacement.replace(/\r?\n/g, eol) + (lastHadEnding ? eol : "");
  return lines.slice(0, start).join("") + body + lines.slice(end).join("");
}

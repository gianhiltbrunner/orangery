import MarkdownIt from "markdown-it";
import { describe, expect, it } from "vitest";
import { editablePlugin, replaceLines, sourceLines, toggleTask } from "./md-edit";

const render = (src: string) => {
  const md = new MarkdownIt({ html: false });
  md.use(editablePlugin);
  return md.render(src);
};

describe("task lists", () => {
  it("renders GFM task items as checkboxes with their source line", () => {
    const html = render("- [ ] one\n- [x] two\n* [X] three\n1. [ ] four\n- not a task\n");
    expect(html).toContain('<input type="checkbox" class="task" data-task-line="0"> one');
    expect(html).toContain('<input type="checkbox" class="task" data-task-line="1" checked> two');
    expect(html).toContain('data-task-line="2" checked> three');
    expect(html).toContain('data-task-line="3"> four');
    expect(html).not.toContain('data-task-line="4"');
    expect(html).toContain('class="task-item"');
  });

  it("ignores brackets that aren't a task item", () => {
    const html = render("[ ] not in a list\n\n```\n- [ ] in code\n```\n\n- [] no space\n- [ ]no gap\n");
    expect(html).not.toContain("<input");
  });

  it("never puts file text into the checkbox markup", () => {
    // html: false still escapes everything the file says.
    const html = render('- [ ] <img src=x onerror="alert(1)">\n');
    expect(html).toContain("&lt;img");
    expect(html.match(/<input/g)).toHaveLength(1);
  });

  it("ticks and unticks exactly one character on that line", () => {
    const src = "# Plan\n\n- [ ] a\n  - [x] nested\n1) [ ] b\n> - [ ] quoted\n";
    expect(toggleTask(src, 2, true)).toBe(src.replace("- [ ] a", "- [x] a"));
    expect(toggleTask(src, 3, false)).toBe(src.replace("- [x] nested", "- [ ] nested"));
    expect(toggleTask(src, 4, true)).toBe(src.replace("1) [ ] b", "1) [x] b"));
    expect(toggleTask(src, 5, true)).toBe(src.replace("> - [ ] quoted", "> - [x] quoted"));
    // A line that isn't (or no longer is) a task item: nothing to change.
    expect(toggleTask(src, 0, true)).toBeNull();
    expect(toggleTask(src, 99, true)).toBeNull();
  });

  it("keeps Windows line endings", () => {
    expect(toggleTask("- [ ] a\r\n- [ ] b\r\n", 1, true)).toBe("- [ ] a\r\n- [x] b\r\n");
  });
});

describe("editing a block in place", () => {
  it("tags paragraphs, headings and list items with their own lines", () => {
    const html = render("# Title\n\nSome text\non two lines\n\n- item\n  - nested\n- [ ] task\n");
    expect(html).toContain('<h1 data-lines="0-1">');
    expect(html).toContain('<p data-lines="2-4">');
    // A list item's own text, not its nested items.
    expect(html).toContain('<li data-lines="5-6">item');
    expect(html).toContain('<li data-lines="6-7">nested');
    expect(html).toContain('<li data-lines="7-8" class="task-item">');
  });

  it("gives the source of a block and swaps only its lines", () => {
    const src = "# Q\n\n1. What should it do?\n2. Anything else?\n\nend\n";
    expect(sourceLines(src, 2, 3)).toBe("1. What should it do?");
    const answered = replaceLines(src, 2, 3, "1. What should it do?\n   > Show the diff first");
    expect(answered).toBe("# Q\n\n1. What should it do?\n   > Show the diff first\n2. Anything else?\n\nend\n");
  });

  it("keeps CRLF, a missing final newline, and refuses ranges that aren't there", () => {
    expect(replaceLines("a\r\nb\r\n", 0, 1, "x\ny")).toBe("x\r\ny\r\nb\r\n");
    expect(replaceLines("a\nb", 1, 2, "c")).toBe("a\nc");
    expect(replaceLines("a\n", 3, 4, "x")).toBeNull();
    expect(replaceLines("a\n", 1, 1, "x")).toBeNull();
  });
});

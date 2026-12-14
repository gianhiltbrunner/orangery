// @vitest-environment happy-dom
import { afterEach, describe, expect, it, vi } from "vitest";
import { createEditor, redo, undo, type EditorActions } from "./codemirror";

const views: { destroy(): void }[] = [];
afterEach(() => {
  views.splice(0).forEach((v) => v.destroy());
  document.body.innerHTML = "";
});

function editor(opts: { vim?: boolean; path?: string } = {}) {
  const host = document.createElement("div");
  document.body.append(host);
  const onChange = vi.fn();
  const onHistory = vi.fn();
  const actions = { save: vi.fn(), quit: vi.fn() } satisfies EditorActions;
  const view = createEditor(host, "one\ntwo\nthree", onChange, opts.path ?? "/r/a.ts", {
    vim: opts.vim,
    actions,
    onHistory,
  });
  views.push(view);
  return { view, onChange, onHistory, actions };
}

/** Runs an ex command (`:w`) through the vim engine in `view`. */
async function ex(view: ReturnType<typeof editor>["view"], command: string) {
  const { Vim, getCM } = await import("@replit/codemirror-vim");
  Vim.handleEx(getCM(view)! as Parameters<typeof Vim.handleEx>[0], command);
  await Promise.resolve();
}

describe("editor", () => {
  it("is a plain editor without vim", async () => {
    const { view } = editor();
    const { getCM } = await import("@replit/codemirror-vim");
    await new Promise((r) => setTimeout(r, 0));
    expect(getCM(view)).toBeNull();
    expect(view.state.doc.toString()).toBe("one\ntwo\nthree");
  });

  it("loads vim when asked, with a mode line", async () => {
    const { view } = editor({ vim: true });
    const { getCM } = await import("@replit/codemirror-vim");
    await vi.waitFor(() => expect(getCM(view)).not.toBeNull());
    await vi.waitFor(() => expect(view.dom.querySelector(".cm-vim-panel")).not.toBeNull());
  });

  it(":w saves and :q leaves; :q! forces", async () => {
    const { view, actions } = editor({ vim: true });
    const { getCM } = await import("@replit/codemirror-vim");
    await vi.waitFor(() => expect(getCM(view)).not.toBeNull());
    await ex(view, "w");
    expect(actions.save).toHaveBeenCalledOnce();
    await ex(view, "q");
    expect(actions.quit).toHaveBeenLastCalledWith(false);
    await ex(view, "q!");
    expect(actions.quit).toHaveBeenLastCalledWith(true);
  });

  it(":wq and :x save, then leave", async () => {
    const { view, actions } = editor({ vim: true });
    const { getCM } = await import("@replit/codemirror-vim");
    await vi.waitFor(() => expect(getCM(view)).not.toBeNull());
    for (const command of ["wq", "x"]) {
      actions.save.mockClear();
      actions.quit.mockClear();
      await ex(view, command);
      await vi.waitFor(() => expect(actions.quit).toHaveBeenCalledWith(false));
      expect(actions.save).toHaveBeenCalledOnce();
      expect(actions.save.mock.invocationCallOrder[0]).toBeLessThan(actions.quit.mock.invocationCallOrder[0]);
    }
  });

  it("ZZ saves and leaves", async () => {
    const { view, actions } = editor({ vim: true });
    const { getCM } = await import("@replit/codemirror-vim");
    await vi.waitFor(() => expect(getCM(view)).not.toBeNull());
    for (const key of ["Z", "Z"]) {
      view.contentDOM.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
    }
    await vi.waitFor(() => expect(actions.quit).toHaveBeenCalledWith(false));
    expect(actions.save).toHaveBeenCalledOnce();
  });

  it("each editor's commands reach that editor's owner", async () => {
    const a = editor({ vim: true });
    const b = editor({ vim: true });
    const { getCM } = await import("@replit/codemirror-vim");
    await vi.waitFor(() => expect(getCM(b.view)).not.toBeNull());
    await ex(b.view, "w");
    expect(b.actions.save).toHaveBeenCalledOnce();
    expect(a.actions.save).not.toHaveBeenCalled();
  });

  // Motions (dd, j, ...) are the vim engine's own and tested there; happy-dom
  // fires selectionchange synchronously, which real editing in it trips over.

  it("loads the language for the file type", async () => {
    const { language } = await import("@codemirror/language");
    const ts = editor({ path: "/r/a.ts" });
    await vi.waitFor(() => expect(ts.view.state.facet(language)?.name).toBe("typescript"), { timeout: 5000 });
    const txt = editor({ path: "/r/notes.txt" });
    await new Promise((r) => setTimeout(r, 50));
    expect(txt.view.state.facet(language)).toBeNull();
  });

  it("undo and redo walk the history and report it", () => {
    const { view, onHistory, onChange } = editor({ path: "/r/notes.txt" });
    view.dispatch({ changes: { from: 0, insert: "zero\n" }, userEvent: "input" });
    expect(onHistory).toHaveBeenLastCalledWith(1, 0);
    undo(view);
    expect(view.state.doc.toString()).toBe("one\ntwo\nthree");
    expect(onHistory).toHaveBeenLastCalledWith(0, 1);
    redo(view);
    expect(view.state.doc.toString()).toBe("zero\none\ntwo\nthree");
    expect(onHistory).toHaveBeenLastCalledWith(1, 0);
    expect(onChange).toHaveBeenLastCalledWith("zero\none\ntwo\nthree");
  });
});

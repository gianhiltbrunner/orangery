// @vitest-environment happy-dom
import { EditorView } from "@codemirror/view";
import { render } from "@testing-library/svelte";
import { describe, expect, it, vi } from "vitest";
import EditView from "./EditView.svelte";

describe("EditView", () => {
  it("loads CodeMirror with the text and reports edits", async () => {
    const onchange = vi.fn();
    const { container, unmount } = render(EditView, { text: "hello", onchange });
    await vi.waitFor(() => expect(container.querySelector(".cm-editor")).not.toBeNull(), { timeout: 3000 });
    const view = EditorView.findFromDOM(container.querySelector(".cm-editor") as HTMLElement)!;
    expect(view.state.doc.toString()).toBe("hello");
    expect(container.querySelector(".cm-lineNumbers")).not.toBeNull();
    view.dispatch({ changes: { from: 5, insert: " world" } });
    expect(onchange).toHaveBeenCalledWith("hello world");
    // Selection-only updates aren't edits.
    view.dispatch({ selection: { anchor: 0 } });
    expect(onchange).toHaveBeenCalledOnce();
    unmount();
    expect(container.querySelector(".cm-editor")).toBeNull();
  });

  it("does not create an editor after unmounting before CodeMirror loaded", async () => {
    const { container, unmount } = render(EditView, { text: "x", onchange: () => {} });
    unmount();
    await new Promise((r) => setTimeout(r, 50));
    expect(container.querySelector(".cm-editor")).toBeNull();
  });
});

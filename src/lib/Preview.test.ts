// @vitest-environment happy-dom
import { ask } from "@tauri-apps/plugin-dialog";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { cleanup, fireEvent, render, screen } from "@testing-library/svelte";
import { tick } from "svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { viewCalls, views } from "../test/ViewStub.svelte";
import { git } from "./git-status.svelte";
import type { TextFile, WriteResult } from "./ipc";
import Preview from "./Preview.svelte";

vi.mock("@tauri-apps/plugin-dialog", () => ({ ask: vi.fn() }));
vi.mock("./preview/CodeView.svelte", () => import("../test/stubs").then((m) => m.stubView("code")));
vi.mock("./preview/DiffView.svelte", () => import("../test/stubs").then((m) => m.stubView("diff")));
vi.mock("./preview/EditView.svelte", () => import("../test/stubs").then((m) => m.stubView("edit")));
vi.mock("./preview/ImageView.svelte", () => import("../test/stubs").then((m) => m.stubView("image")));
vi.mock("./preview/MarkdownView.svelte", () => import("../test/stubs").then((m) => m.stubView("markdown")));
vi.mock("./preview/PdfView.svelte", () => import("../test/stubs").then((m) => m.stubView("pdf")));

const askMock = vi.mocked(ask);

/** Fake disk: path → file, or an error string. */
let disk: Record<string, Partial<TextFile> | string>;
let writes: { path: string; contents: string; expected: string | null }[];
let writeResult: (() => WriteResult) | null;

const textFile = (text: string, extra: Partial<TextFile> = {}): TextFile => ({
  text,
  size: text.length,
  truncated: false,
  binary: false,
  token: "t1",
  ...extra,
});

beforeEach(() => {
  disk = {};
  writes = [];
  writeResult = null;
  askMock.mockReset();
  git.files = new Map();
  mockIPC((cmd, args) => {
    const a = args as Record<string, unknown>;
    if (cmd === "read_text") {
      const f = disk[a.path as string];
      if (f === undefined) throw { kind: "not_found", message: `No such file or directory: ${a.path}` };
      if (typeof f === "string") throw f;
      return textFile(f.text ?? "", f);
    }
    if (cmd === "write_text") {
      writes.push(a as (typeof writes)[number]);
      return writeResult ? writeResult() : { status: "saved", token: `t${writes.length + 1}` };
    }
  });
});

afterEach(() => {
  cleanup();
  clearMocks();
});

function setup(path: string, props: Record<string, unknown> = {}) {
  const onopen = vi.fn();
  const onclose = vi.fn();
  const r = render(Preview, { root: "/r", path, version: 0, onopen, onclose, ...props });
  return { onopen, onclose, ...r };
}

const shown = () => screen.queryByTestId("view")?.dataset.view ?? null;
const button = (name: string) => screen.getByRole<HTMLButtonElement>("button", { name });

describe("Preview", () => {
  it("shows text files in the code view with size and relative path", async () => {
    disk["/r/src/a.ts"] = { text: "const a = 1;", size: 1536 };
    setup("/r/src/a.ts", { lines: { start: 2, end: 3 } });
    await vi.waitFor(() => expect(shown()).toBe("code"));
    expect(views.get("code")).toMatchObject({ path: "/r/src/a.ts", text: "const a = 1;", lines: { start: 2, end: 3 } });
    expect(screen.getByText("src/a.ts")).toBeTruthy();
    expect(screen.getByText("1.5 KB")).toBeTruthy();
  });

  it("notes truncated and binary files", async () => {
    disk["/r/big.log"] = { text: "x", size: 3 * 1024 ** 2, truncated: true };
    const { rerender } = setup("/r/big.log");
    await screen.findByText(/truncated to 2 MB/);
    expect(screen.getByText(/3\.0 MB/)).toBeTruthy();
    disk["/r/a.bin"] = { size: 10, binary: true };
    await rerender({ path: "/r/a.bin" });
    await screen.findByText("Binary file (10 B), not shown.");
    expect(shown()).toBeNull();
  });

  it("renders markdown with the open callback", async () => {
    disk["/r/README.md"] = { text: "# Hi" };
    const { onopen } = setup("/r/README.md");
    await vi.waitFor(() => expect(shown()).toBe("markdown"));
    expect(views.get("markdown")!.onopen).toBe(onopen);
  });

  it("shows images and PDFs without reading them as text", async () => {
    const { rerender } = setup("/r/logo.png", { version: 3 });
    expect(shown()).toBe("image");
    expect(views.get("image")).toMatchObject({ path: "/r/logo.png", version: 3 });
    await rerender({ path: "/r/doc.pdf" });
    expect(shown()).toBe("pdf");
    expect(screen.queryByRole("button", { name: "Edit" })).toBeNull();
  });

  it("explains a missing file and shows other errors as they are", async () => {
    const { rerender } = setup("/r/gone.ts");
    await screen.findByText("This file no longer exists.");
    disk["/r/locked.ts"] = "Permission denied";
    await rerender({ path: "/r/locked.ts" });
    await screen.findByText("Permission denied");
  });

  it("reloads on a version bump and keeps the latest result for the path", async () => {
    disk["/r/a.ts"] = { text: "one" };
    const { rerender } = setup("/r/a.ts");
    await vi.waitFor(() => expect(views.get("code")?.text).toBe("one"));
    disk["/r/a.ts"] = { text: "two" };
    await rerender({ version: 1 });
    await vi.waitFor(() => expect(views.get("code")?.text).toBe("two"));
  });

  it("keeps the loaded file when a reload finds identical content", async () => {
    disk["/r/a.ts"] = { text: "same", size: 1536 };
    const { rerender } = setup("/r/a.ts");
    await screen.findByText("1.5 KB");
    const before = views.get("code");
    // Same text and token: nothing is replaced (the size here only shows it).
    disk["/r/a.ts"] = { text: "same", size: 3072 };
    await rerender({ version: 1 });
    await new Promise((r) => setTimeout(r, 10));
    expect(screen.getByText("1.5 KB")).toBeTruthy();
    expect(views.get("code")).toBe(before);
    // A new token is a real change.
    disk["/r/a.ts"] = { text: "same", size: 3072, token: "t2" };
    await rerender({ version: 2 });
    await screen.findByText("3.0 KB");
  });

  it("toggles between file and changes for changed files", async () => {
    disk["/r/a.ts"] = { text: "x" };
    git.files = new Map([["/r/a.ts", "modified"]]);
    setup("/r/a.ts");
    await vi.waitFor(() => expect(shown()).toBe("code"));
    await fireEvent.click(button("Changes"));
    expect(shown()).toBe("diff");
    expect(views.get("diff")).toMatchObject({ root: "/r", path: "/r/a.ts" });
    expect(screen.queryByRole("button", { name: "Edit" })).toBeNull();
    await fireEvent.click(button("File"));
    expect(shown()).toBe("code");
  });

  it("opens in diff mode when asked and returns to it for the next file", async () => {
    disk["/r/a.ts"] = { text: "x" };
    disk["/r/b.ts"] = { text: "y" };
    const { rerender } = setup("/r/a.ts", { mode: "diff" });
    expect(shown()).toBe("diff");
    await fireEvent.click(button("File"));
    await vi.waitFor(() => expect(shown()).toBe("code"));
    await rerender({ path: "/r/b.ts" });
    expect(shown()).toBe("diff");
  });

  it("closes, asking first only with unsaved edits", async () => {
    disk["/r/a.ts"] = { text: "x" };
    const { onclose } = setup("/r/a.ts");
    await fireEvent.click(screen.getByTitle<HTMLButtonElement>("Close preview (Esc)"));
    await vi.waitFor(() => expect(onclose).toHaveBeenCalledOnce());
    expect(askMock).not.toHaveBeenCalled();
  });
});

describe("Preview editing", () => {
  async function startEditing(path = "/r/a.ts", text = "old") {
    disk[path] = { text };
    const r = setup(path);
    await fireEvent.click(await screen.findByRole("button", { name: "Edit" }));
    expect(shown()).toBe("edit");
    const change = async (t: string) => {
      (views.get("edit")!.onchange as (t: string) => void)(t);
      await tick();
    };
    return { ...r, change };
  }

  const ctrlS = () => new KeyboardEvent("keydown", { key: "s", ctrlKey: true, bubbles: true, cancelable: true });

  it("edits, marks unsaved changes and saves with Ctrl+S", async () => {
    const { change } = await startEditing();
    expect(views.get("edit")!.text).toBe("old");
    expect(screen.getByTitle<HTMLButtonElement>("Save (Ctrl+S)").disabled).toBe(true);
    await change("new");
    expect(screen.getByTitle("Unsaved changes")).toBeTruthy();
    expect(screen.getByTitle<HTMLButtonElement>("Save (Ctrl+S)").disabled).toBe(false);
    const e = ctrlS();
    screen.getByTestId("view").dispatchEvent(e);
    expect(e.defaultPrevented).toBe(true);
    await vi.waitFor(() => expect(writes).toEqual([{ path: "/r/a.ts", contents: "new", expected: "t1" }]));
    await vi.waitFor(() => expect(screen.queryByTitle("Unsaved changes")).toBeNull());
  });

  it("shows a conflict banner when the file changed on disk, and can overwrite", async () => {
    const { change } = await startEditing();
    await change("mine");
    writeResult = () => ({ status: "conflict" });
    disk["/r/a.ts"] = { text: "theirs", token: "t9" };
    await fireEvent.click(screen.getByTitle<HTMLButtonElement>("Save (Ctrl+S)"));
    await screen.findByText("This file changed on disk.");
    writeResult = null;
    await fireEvent.click(button("Overwrite"));
    await vi.waitFor(() => expect(writes.at(-1)).toEqual({ path: "/r/a.ts", contents: "mine", expected: "t9" }));
    await vi.waitFor(() => expect(screen.queryByText("This file changed on disk.")).toBeNull());
  });

  it("reloads the disk version from the conflict banner", async () => {
    const { change } = await startEditing();
    await change("mine");
    writeResult = () => ({ status: "conflict" });
    disk["/r/a.ts"] = { text: "theirs", token: "t9" };
    await fireEvent.click(screen.getByTitle<HTMLButtonElement>("Save (Ctrl+S)"));
    await fireEvent.click(await screen.findByRole("button", { name: "Reload (discard my edits)" }));
    expect(views.get("edit")!.text).toBe("theirs");
    expect(screen.queryByTitle("Unsaved changes")).toBeNull();
  });

  it("reports a deleted file on save conflict", async () => {
    const { change } = await startEditing();
    await change("mine");
    writeResult = () => ({ status: "conflict" });
    delete disk["/r/a.ts"];
    await fireEvent.click(screen.getByTitle<HTMLButtonElement>("Save (Ctrl+S)"));
    await screen.findByText("This file was deleted on disk.");
    expect(screen.queryByRole("button", { name: "Reload (discard my edits)" })).toBeNull();
  });

  it("shows save errors", async () => {
    const { change } = await startEditing();
    await change("mine");
    writeResult = () => {
      throw "disk full";
    };
    await fireEvent.click(screen.getByTitle<HTMLButtonElement>("Save (Ctrl+S)"));
    await screen.findByText("Could not save: disk full");
  });

  it("Escape leaves the editor, asking only with unsaved edits", async () => {
    const { change } = await startEditing();
    const esc = () => new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true });
    const outer = vi.fn();
    window.addEventListener("keydown", outer);
    await change("mine");
    askMock.mockResolvedValueOnce(false);
    screen.getByTestId("view").dispatchEvent(esc());
    await vi.waitFor(() => expect(askMock).toHaveBeenCalledOnce());
    expect(shown()).toBe("edit");
    // Esc that the editor already handled (e.g. closing search) is left alone.
    const handled = esc();
    handled.preventDefault();
    screen.getByTestId("view").dispatchEvent(handled);
    expect(askMock).toHaveBeenCalledOnce();
    askMock.mockResolvedValueOnce(true);
    screen.getByTestId("view").dispatchEvent(esc());
    await vi.waitFor(() => expect(shown()).toBe("code"));
    expect(outer).not.toHaveBeenCalled();
    window.removeEventListener("keydown", outer);
  });

  it("Done without edits leaves at once", async () => {
    await startEditing();
    await fireEvent.click(screen.getByTitle<HTMLButtonElement>("Stop editing (Esc)"));
    await vi.waitFor(() => expect(shown()).toBe("code"));
    expect(askMock).not.toHaveBeenCalled();
  });

  it("asks before switching files with unsaved edits; keeping them goes back", async () => {
    const { change, rerender, onopen } = await startEditing();
    await change("mine");
    disk["/r/b.ts"] = { text: "b" };
    askMock.mockResolvedValueOnce(false);
    await rerender({ path: "/r/b.ts" });
    await vi.waitFor(() => expect(onopen).toHaveBeenCalledWith("/r/a.ts"));
    expect(askMock.mock.calls[0][0]).toBe("Discard your unsaved changes to a.ts?");
  });

  it("drops edits when switching files and the user agrees, or when nothing is unsaved", async () => {
    const { change, rerender, component, onopen } = await startEditing();
    expect(component.hasUnsavedEdits()).toBe(false);
    await change("mine");
    expect(component.hasUnsavedEdits()).toBe(true);
    expect(await (askMock.mockResolvedValueOnce(false), component.canLeave())).toBe(false);
    disk["/r/b.ts"] = { text: "b" };
    askMock.mockResolvedValueOnce(true);
    await rerender({ path: "/r/b.ts" });
    await vi.waitFor(() => expect(views.get("code")?.text).toBe("b"));
    expect(onopen).not.toHaveBeenCalled();
    expect(await component.canLeave()).toBe(true);
  });

  it("follows disk changes while editing without edits", async () => {
    const { rerender } = await startEditing();
    disk["/r/a.ts"] = { text: "formatted", token: "t5" };
    await rerender({ version: 1 });
    await vi.waitFor(() => expect(views.get("edit")!.text).toBe("formatted"));
  });

  it("flags a deletion on disk while editing", async () => {
    const { change, rerender } = await startEditing();
    await change("mine");
    delete disk["/r/a.ts"];
    await rerender({ version: 1 });
    await screen.findByText("This file was deleted on disk.");
  });

  it("closing with unsaved edits asks first", async () => {
    const { change, onclose } = await startEditing();
    await change("mine");
    askMock.mockResolvedValueOnce(false);
    await fireEvent.click(screen.getByTitle<HTMLButtonElement>("Close preview (Esc)"));
    await vi.waitFor(() => expect(askMock).toHaveBeenCalledOnce());
    expect(onclose).not.toHaveBeenCalled();
    askMock.mockResolvedValueOnce(true);
    await fireEvent.click(screen.getByTitle<HTMLButtonElement>("Close preview (Esc)"));
    await vi.waitFor(() => expect(onclose).toHaveBeenCalledOnce());
  });

  describe("orangery edit ($EDITOR)", () => {
    const MSG = "/repo/.git/COMMIT_EDITMSG";
    const request = { id: 7, path: MSG, label: "Claude" };
    const change = async (t: string) => {
      (views.get("edit")!.onchange as (t: string) => void)(t);
      await tick();
    };

    async function waitingEdit(text = "") {
      disk[MSG] = { text };
      const oneditdone = vi.fn();
      const r = setup(MSG, { editFor: request, oneditdone });
      await vi.waitFor(() => expect(shown()).toBe("edit"));
      return { ...r, oneditdone };
    }

    it("opens the requested file straight in the editor and says who waits", async () => {
      const { oneditdone } = await waitingEdit("# Please enter the commit message");
      expect(views.get("edit")!.text).toBe("# Please enter the commit message");
      expect(screen.getByText("Claude").closest(".banner")!.textContent).toContain("is waiting for this file");
      expect(screen.getByTitle("Save and hand back (Esc)").classList.contains("primary")).toBe(true);
      expect(oneditdone).not.toHaveBeenCalled();
    });

    it("Done saves the text and hands the file back, without asking", async () => {
      const { oneditdone } = await waitingEdit();
      await change("Fix the build");
      await fireEvent.click(screen.getByTitle("Save and hand back (Esc)"));
      await vi.waitFor(() => expect(oneditdone).toHaveBeenCalledWith(7));
      expect(writes).toEqual([{ path: MSG, contents: "Fix the build", expected: "t1" }]);
      expect(askMock).not.toHaveBeenCalled();
      expect(shown()).toBe("code");
      expect(screen.queryByText("is waiting for this file", { exact: false })).toBeNull();
    });

    it("Done without changes hands it back at once", async () => {
      const { oneditdone } = await waitingEdit("text");
      await fireEvent.click(screen.getByTitle("Save and hand back (Esc)"));
      await vi.waitFor(() => expect(oneditdone).toHaveBeenCalledOnce());
      expect(writes).toEqual([]);
    });

    it("Escape does the same as Done", async () => {
      const { oneditdone } = await waitingEdit();
      await change("msg");
      screen
        .getByTestId("view")
        .dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
      await vi.waitFor(() => expect(oneditdone).toHaveBeenCalledWith(7));
      expect(writes.map((w) => w.contents)).toEqual(["msg"]);
    });

    it("keeps editing when saving hits a conflict, and doesn't hand back", async () => {
      const { oneditdone } = await waitingEdit("a");
      writeResult = () => ({ status: "conflict" });
      await change("b");
      await fireEvent.click(screen.getByTitle("Save and hand back (Esc)"));
      await vi.waitFor(() => expect(screen.getByText("This file changed on disk.")).toBeTruthy());
      expect(shown()).toBe("edit");
      expect(oneditdone).not.toHaveBeenCalled();
    });

    it("hands back binary or truncated files without editing them", async () => {
      disk[MSG] = { text: "", binary: true };
      const oneditdone = vi.fn();
      setup(MSG, { editFor: request, oneditdone });
      await vi.waitFor(() => expect(oneditdone).toHaveBeenCalledWith(7));
      expect(shown()).not.toBe("edit");
    });

    it("waits for the requested file to be shown", async () => {
      disk["/r/a.ts"] = { text: "x" };
      disk[MSG] = { text: "" };
      const oneditdone = vi.fn();
      const { rerender } = setup("/r/a.ts", { editFor: request, oneditdone });
      await vi.waitFor(() => expect(shown()).toBe("code"));
      await rerender({ path: MSG });
      await vi.waitFor(() => expect(shown()).toBe("edit"));
      expect(oneditdone).not.toHaveBeenCalled();
    });

    it("an ordinary edit of another file is not handed to anyone", async () => {
      disk["/r/a.ts"] = { text: "x" };
      const oneditdone = vi.fn();
      setup("/r/a.ts", { editFor: null, oneditdone });
      await fireEvent.click(await screen.findByRole("button", { name: "Edit" }));
      await fireEvent.click(screen.getByTitle("Stop editing (Esc)"));
      expect(oneditdone).not.toHaveBeenCalled();
      expect(screen.queryByText("is waiting for this file", { exact: false })).toBeNull();
    });

    it("starts again for a new request on the same file", async () => {
      const { oneditdone, rerender } = await waitingEdit();
      await fireEvent.click(screen.getByTitle("Save and hand back (Esc)"));
      await vi.waitFor(() => expect(oneditdone).toHaveBeenCalledWith(7));
      await rerender({ editFor: { ...request, id: 8 } });
      await vi.waitFor(() => expect(shown()).toBe("edit"));
      await fireEvent.click(screen.getByTitle("Save and hand back (Esc)"));
      await vi.waitFor(() => expect(oneditdone).toHaveBeenCalledWith(8));
    });
  });

  describe("vim keys", () => {
    const key = (k: string, opts: KeyboardEventInit = {}) => {
      const e = new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true, ...opts });
      document.querySelector(".scroll-host")!.dispatchEvent(e);
      return e;
    };

    it("i or e starts editing, only with vim on", async () => {
      disk["/r/a.ts"] = { text: "x" };
      const { rerender } = setup("/r/a.ts");
      await vi.waitFor(() => expect(shown()).toBe("code"));
      expect(key("i").defaultPrevented).toBe(false);
      expect(shown()).toBe("code");
      await rerender({ vim: true });
      expect(key("i").defaultPrevented).toBe(true);
      await vi.waitFor(() => expect(shown()).toBe("edit"));
      expect(views.get("edit")).toMatchObject({ vim: true, path: "/r/a.ts" });
    });

    it("e edits too, but not files that can't be edited", async () => {
      disk["/r/a.bin"] = { text: "", binary: true };
      setup("/r/a.bin", { vim: true });
      await vi.waitFor(() => expect(screen.getByText(/Binary file/)).toBeTruthy());
      expect(key("e").defaultPrevented).toBe(false);
    });

    it("j/k scroll, gg/G jump, Ctrl-d/u scroll half a page", async () => {
      disk["/r/a.ts"] = { text: "x" };
      setup("/r/a.ts", { vim: true });
      await vi.waitFor(() => expect(shown()).toBe("code"));
      const host = document.querySelector<HTMLElement>(".scroll-host")!;
      const by = vi.spyOn(host, "scrollBy").mockImplementation(() => {});
      Object.defineProperty(host, "clientHeight", { value: 400 });
      Object.defineProperty(host, "scrollHeight", { value: 5000 });
      key("j");
      key("k");
      key("d", { ctrlKey: true });
      key("u", { ctrlKey: true });
      expect(by.mock.calls.map((c) => (c[0] as ScrollToOptions).top)).toEqual([40, -40, 200, -200]);
      key("G");
      expect(host.scrollTop).toBe(5000);
      key("g");
      expect(host.scrollTop).toBe(5000); // one g isn't enough
      key("g");
      expect(host.scrollTop).toBe(0);
      // Other keys and app shortcuts pass through.
      expect(key("x").defaultPrevented).toBe(false);
      expect(key("j", { metaKey: true }).defaultPrevented).toBe(false);
      expect(key("c", { ctrlKey: true }).defaultPrevented).toBe(false);
    });

    it("Esc in the editor belongs to vim; the preview stays in edit mode", async () => {
      disk["/r/a.ts"] = { text: "x" };
      setup("/r/a.ts", { vim: true });
      await vi.waitFor(() => expect(shown()).toBe("code"));
      key("i");
      await vi.waitFor(() => expect(shown()).toBe("edit"));
      screen
        .getByTestId("view")
        .dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
      await tick();
      expect(shown()).toBe("edit");
    });

    type Actions = { save: () => Promise<void>; quit: (f: boolean) => Promise<void> };
    async function vimEditing(text = "old") {
      disk["/r/a.ts"] = { text };
      const r = setup("/r/a.ts", { vim: true });
      await vi.waitFor(() => expect(shown()).toBe("code"));
      key("i");
      await vi.waitFor(() => expect(shown()).toBe("edit"));
      const actions = () => views.get("edit")!.actions as Actions;
      const type = async (t: string) => {
        (views.get("edit")!.onchange as (t: string) => void)(t);
        await tick();
      };
      return { ...r, actions, type };
    }

    it(":w saves and stays; :q then closes the file view", async () => {
      const { actions, type, onclose } = await vimEditing();
      await type("new");
      await actions().save();
      expect(writes.map((w) => w.contents)).toEqual(["new"]);
      expect(shown()).toBe("edit");
      await actions().quit(false);
      expect(onclose).toHaveBeenCalledOnce();
      expect(askMock).not.toHaveBeenCalled();
    });

    it(":q with unsaved edits asks; keeping them stays open", async () => {
      const { actions, type, onclose } = await vimEditing();
      await type("unsaved");
      askMock.mockResolvedValueOnce(false);
      await actions().quit(false);
      expect(askMock).toHaveBeenCalledOnce();
      expect(onclose).not.toHaveBeenCalled();
      expect(shown()).toBe("edit");
      askMock.mockResolvedValueOnce(true);
      await actions().quit(false);
      expect(onclose).toHaveBeenCalledOnce();
      expect(writes).toEqual([]);
    });

    it(":q! closes without asking and drops edits", async () => {
      const { actions, type, onclose } = await vimEditing();
      await type("unsaved");
      await actions().quit(true);
      expect(onclose).toHaveBeenCalledOnce();
      expect(askMock).not.toHaveBeenCalled();
      expect(writes).toEqual([]);
    });

    it(":wq saves, then closes", async () => {
      const { actions, type, onclose } = await vimEditing();
      await type("done");
      await actions().save();
      await actions().quit(false);
      expect(writes.map((w) => w.contents)).toEqual(["done"]);
      expect(onclose).toHaveBeenCalledOnce();
      expect(askMock).not.toHaveBeenCalled();
    });
  });

  describe("starting to edit, new files, undo", () => {
    it("beginEdit (⌘E) edits an editable file and says so", async () => {
      disk["/r/a.ts"] = { text: "x" };
      const { component } = setup("/r/a.ts");
      await vi.waitFor(() => expect(shown()).toBe("code"));
      expect(screen.getByTitle(/Edit this file \((Ctrl\+Shift\+E|⌘E)\)/)).toBeTruthy();
      expect(component.beginEdit()).toBe(true);
      await vi.waitFor(() => expect(shown()).toBe("edit"));
      expect(component.beginEdit()).toBe(true); // already editing
    });

    it("beginEdit refuses what can't be edited", async () => {
      disk["/r/big.log"] = { text: "", truncated: true };
      const { component } = setup("/r/big.log");
      await vi.waitFor(() => expect(screen.getByText(/truncated/)).toBeTruthy());
      expect(component.beginEdit()).toBe(false);
      expect(shown()).toBe("code");
    });

    it("the Edit button names the vim key when vim is on", async () => {
      disk["/r/a.ts"] = { text: "x" };
      setup("/r/a.ts", { vim: true });
      await vi.waitFor(() => expect(shown()).toBe("code"));
      expect(screen.getByTitle(/Edit this file \(.* or i\)/)).toBeTruthy();
    });

    it("autoEdit opens a (new) file straight in the editor, once per request", async () => {
      disk["/r/new.ts"] = { text: "" };
      const { rerender } = setup("/r/new.ts", { autoEdit: { path: "/r/new.ts", n: 1 } });
      await vi.waitFor(() => expect(shown()).toBe("edit"));
      await fireEvent.click(screen.getByTitle("Stop editing (Esc)"));
      await vi.waitFor(() => expect(shown()).toBe("code"));
      // The same request doesn't reopen it; a new one does.
      await rerender({ autoEdit: { path: "/r/new.ts", n: 1 } });
      await tick();
      expect(shown()).toBe("code");
      await rerender({ autoEdit: { path: "/r/new.ts", n: 2 } });
      await vi.waitFor(() => expect(shown()).toBe("edit"));
    });

    it("autoEdit for another file does nothing here", async () => {
      disk["/r/a.ts"] = { text: "x" };
      setup("/r/a.ts", { autoEdit: { path: "/r/other.ts", n: 1 } });
      await vi.waitFor(() => expect(shown()).toBe("code"));
      await tick();
      expect(shown()).toBe("code");
    });

    it("undo and redo buttons follow the editor's history and call it", async () => {
      disk["/r/a.ts"] = { text: "x" };
      setup("/r/a.ts");
      await fireEvent.click(await screen.findByRole("button", { name: "Edit" }));
      const undo = () => screen.getByTitle<HTMLButtonElement>(/^Undo/);
      const redo = () => screen.getByTitle<HTMLButtonElement>(/^Redo/);
      expect([undo().disabled, redo().disabled]).toEqual([true, true]);
      const report = views.get("edit")!.onhistory as (u: number, r: number) => void;
      report(2, 0);
      await tick();
      expect([undo().disabled, redo().disabled]).toEqual([false, true]);
      viewCalls.length = 0;
      await fireEvent.click(undo());
      report(1, 1);
      await tick();
      expect([undo().disabled, redo().disabled]).toEqual([false, false]);
      await fireEvent.click(redo());
      expect(viewCalls).toEqual(["edit:undo", "edit:redo"]);
    });

    it("a fresh edit starts with an empty history", async () => {
      disk["/r/a.ts"] = { text: "x" };
      setup("/r/a.ts");
      await fireEvent.click(await screen.findByRole("button", { name: "Edit" }));
      (views.get("edit")!.onhistory as (u: number, r: number) => void)(3, 0);
      await tick();
      await fireEvent.click(screen.getByTitle("Stop editing (Esc)"));
      await fireEvent.click(await screen.findByRole("button", { name: "Edit" }));
      expect(screen.getByTitle<HTMLButtonElement>(/^Undo/).disabled).toBe(true);
    });
  });
});

describe("acting in rendered Markdown", () => {
  const md = "# Questions\n\n- [ ] Ship it?\n- [ ] Tests green?\n\n1. Which colour?\n";
  type MdProps = {
    ontask?: (line: number, checked: boolean) => void;
    onedit?: (start: number, end: number, text: string) => void;
    text: string;
  };
  const view = () => views.get("markdown") as MdProps;

  it("ticks a task by saving that one line, against the version shown", async () => {
    disk["/r/q.md"] = { text: md, token: "v1" };
    setup("/r/q.md");
    await vi.waitFor(() => expect(shown()).toBe("markdown"));
    view().ontask!(3, true);
    await vi.waitFor(() => expect(writes).toHaveLength(1));
    expect(writes[0]).toMatchObject({ path: "/r/q.md", expected: "v1" });
    expect(writes[0].contents).toBe(md.replace("- [ ] Tests green?", "- [x] Tests green?"));
    // The view shows the saved text right away.
    await vi.waitFor(() => expect(view().text).toBe(writes[0].contents));
  });

  it("answers in place by swapping only that block's lines", async () => {
    disk["/r/q.md"] = { text: md, token: "v1" };
    setup("/r/q.md");
    await vi.waitFor(() => expect(shown()).toBe("markdown"));
    view().onedit!(5, 6, "1. Which colour?\n   > Orange");
    await vi.waitFor(() => expect(writes).toHaveLength(1));
    expect(writes[0].contents).toBe(md.replace("1. Which colour?\n", "1. Which colour?\n   > Orange\n"));
  });

  it("never overwrites a newer version: says so and shows it", async () => {
    disk["/r/q.md"] = { text: md, token: "v1" };
    writeResult = () => ({ status: "conflict" });
    setup("/r/q.md");
    await vi.waitFor(() => expect(shown()).toBe("markdown"));
    disk["/r/q.md"] = { text: md + "\n2. Added by the agent\n", token: "v2" };
    view().ontask!(2, true);
    await vi.waitFor(() => expect(screen.getByText(/changed on disk, so your change wasn't saved/)).toBeTruthy());
    await vi.waitFor(() => expect(view().text).toContain("Added by the agent"));
    expect(writes).toHaveLength(1);
  });

  it("offers no ticking or editing for a file shown truncated", async () => {
    disk["/r/big.md"] = { text: md, truncated: true };
    setup("/r/big.md");
    await vi.waitFor(() => expect(shown()).toBe("markdown"));
    expect(view().ontask).toBeUndefined();
    expect(view().onedit).toBeUndefined();
  });
});

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { makeWorkspace } from "../../test/workspace-fixture";
import { IpcError } from "../errors";

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

describe("opening folders and files", () => {
  it("opens a folder, closing the shown file", async () => {
    const { ws, store } = makeWorkspace();
    ws.selected = "/old/a.ts";
    await ws.setRoot("/r");
    expect(ws.root).toBe("/r");
    expect(ws.selected).toBeNull();
    expect(store.current).toBe("/r");
  });

  it("does nothing for the open folder (or a symlink to it)", async () => {
    const { ws, deps } = makeWorkspace({}, { resolveFolder: vi.fn(async () => "/r") });
    ws.root = "/r";
    ws.selected = "/r/a.ts";
    await ws.setRoot("/link");
    expect(deps.openRoot).not.toHaveBeenCalled();
    expect(ws.selected).toBe("/r/a.ts");
  });

  it("stays when the user keeps unsaved edits, and a failing dialog never traps", async () => {
    const keep = makeWorkspace({ canLeave: vi.fn(async () => false) });
    await keep.ws.setRoot("/r");
    expect(keep.ws.root).toBeNull();
    const broken = makeWorkspace({ canLeave: vi.fn(async () => Promise.reject(new Error("no dialog"))) });
    await broken.ws.setRoot("/r");
    expect(broken.ws.root).toBe("/r");
  });

  it("reports a folder that can't be opened", async () => {
    const { ws } = makeWorkspace({}, { openRoot: vi.fn(async () => Promise.reject("gone")) });
    await ws.setRoot("/r");
    expect(ws.error).toBe("Could not open /r: gone");
  });

  it("opens the startup profile in a folder without tabs, once ready", async () => {
    const { ws, store, settings } = makeWorkspace();
    settings.profiles[0].enabled = true;
    settings.startup = settings.profiles[0].id;
    await ws.setRoot("/a");
    expect(store.list).toHaveLength(0);
    ws.ready = true;
    await ws.setRoot("/b");
    expect(store.visible.map((s) => s.folder)).toEqual(["/b"]);
  });

  it("selectFile resets lines and mode; openFile reveals and counts requests", () => {
    const { ws, views } = makeWorkspace();
    ws.openFile("/r/a.ts", { start: 2, end: 3 }, "diff");
    expect([ws.selected, ws.highlight, ws.mode, ws.request]).toEqual(["/r/a.ts", { start: 2, end: 3 }, "diff", 1]);
    expect(views.reveal).toHaveBeenCalledWith("/r/a.ts");
    ws.openFile("/r/a.ts");
    expect(ws.request).toBe(2);
    ws.selectFile("/r/b.ts");
    expect([ws.selected, ws.highlight, ws.mode]).toEqual(["/r/b.ts", null, "file"]);
  });
});

describe("the edit lifecycle (`orangery edit`)", () => {
  it("opens the file for the waiting program, and ends the edit when the user leaves it", () => {
    const { ws, deps } = makeWorkspace();
    ws.root = "/r";
    ws.beginAgentEdit(7, "/r/COMMIT_EDITMSG", "Claude");
    expect(ws.agentEdit).toEqual({ id: 7, path: "/r/COMMIT_EDITMSG", label: "Claude" });
    expect(ws.selected).toBe("/r/COMMIT_EDITMSG");
    ws.endEditIfLeft();
    expect(deps.editDone).not.toHaveBeenCalled();
    ws.selectFile("/r/other.ts");
    ws.endEditIfLeft();
    expect(deps.editDone).toHaveBeenCalledWith(7);
    expect(ws.agentEdit).toBeNull();
  });

  it("closing the preview ends it too", () => {
    const { ws, deps } = makeWorkspace();
    ws.root = "/r";
    ws.beginAgentEdit(1, "/r/a", "A session");
    ws.closeFile();
    ws.endEditIfLeft();
    expect(deps.editDone).toHaveBeenCalledWith(1);
  });

  it("a second request finishes the first", () => {
    const { ws, deps } = makeWorkspace();
    ws.root = "/r";
    ws.beginAgentEdit(1, "/r/a", "x");
    ws.beginAgentEdit(2, "/r/b", "y");
    expect(deps.editDone).toHaveBeenCalledWith(1);
    expect(ws.agentEdit?.id).toBe(2);
  });

  it("without an open folder it's done at once, so the program never hangs", () => {
    const { ws, deps } = makeWorkspace();
    ws.beginAgentEdit(3, "/r/a", "x");
    expect(deps.editDone).toHaveBeenCalledWith(3);
    expect(ws.agentEdit).toBeNull();
    expect(ws.toast).toBe("Open a folder to edit files in Orangery");
  });

  it("finishing an edit that isn't the current one leaves the current one", () => {
    const { ws } = makeWorkspace();
    ws.root = "/r";
    ws.beginAgentEdit(2, "/r/b", "y");
    ws.finishEdit(1);
    expect(ws.agentEdit?.id).toBe(2);
  });
});

describe("new files", () => {
  it("needs an open folder", () => {
    const { ws } = makeWorkspace();
    ws.startNewFile();
    expect(ws.newFile).toBeNull();
    expect(ws.toast).toBe("Open a folder first");
  });

  it("defaults to the shown file's folder, else the root", () => {
    const { ws } = makeWorkspace();
    ws.root = "/r";
    ws.startNewFile();
    expect(ws.newFile?.dir).toBe("/r");
    ws.selected = "/r/src/a.ts";
    ws.startNewFile();
    expect(ws.newFile?.dir).toBe("/r/src");
    ws.startNewFile("/r/docs");
    expect(ws.newFile?.dir).toBe("/r/docs");
  });

  it("creates the file, opens it and starts editing", async () => {
    const { ws, deps } = makeWorkspace();
    ws.root = "/r";
    ws.startNewFile();
    ws.newFile!.name = "  b.ts ";
    await ws.createNewFile();
    expect(deps.createFile).toHaveBeenCalledWith("/r/b.ts");
    expect(ws.newFile).toBeNull();
    expect(ws.selected).toBe("/r/b.ts");
    expect(ws.autoEdit).toEqual({ path: "/r/b.ts", n: 1 });
  });

  it("uses backslashes in Windows folders and ignores an empty name", async () => {
    const { ws, deps } = makeWorkspace();
    ws.root = "C:\\r";
    ws.startNewFile();
    await ws.createNewFile();
    expect(deps.createFile).not.toHaveBeenCalled();
    ws.newFile!.name = "x.md";
    await ws.createNewFile();
    expect(deps.createFile).toHaveBeenCalledWith("C:\\r\\x.md");
  });

  it("keeps the prompt open with the error", async () => {
    const createFile = vi.fn(async () => Promise.reject(new IpcError("exists", "/r/b.ts: File exists")));
    const { ws } = makeWorkspace({}, { createFile });
    ws.root = "/r";
    ws.startNewFile();
    ws.newFile!.name = "b.ts";
    await ws.createNewFile();
    expect(ws.newFile?.error).toBe("b.ts already exists");
    // Other errors (even ones mentioning "exists") are shown as they are.
    createFile.mockRejectedValue(new IpcError("io", "parent folder no longer exists"));
    await ws.createNewFile();
    expect(ws.newFile?.error).toBe("parent folder no longer exists");
  });
});

describe("deleting from the tree", () => {
  it("closes the preview when the shown file went with it", async () => {
    const { ws, deps } = makeWorkspace({ hasUnsavedEdits: vi.fn(() => true) });
    ws.selected = "/r/d/a.ts";
    await ws.deleteFromTree("/r/d", true);
    expect(deps.deleteEntry).toHaveBeenCalledWith("/r/d", true, "/r/d/a.ts", true);
    expect(ws.selected).toBeNull();
  });

  it("keeps it when the user cancelled or another file is shown", async () => {
    const { ws } = makeWorkspace({}, { deleteEntry: vi.fn(async () => "cancelled" as const) });
    ws.selected = "/r/a.ts";
    await ws.deleteFromTree("/r/a.ts", false);
    expect(ws.selected).toBe("/r/a.ts");
    const other = makeWorkspace();
    other.ws.selected = "/r/b.ts";
    await other.ws.deleteFromTree("/r/a.ts", false);
    expect(other.ws.selected).toBe("/r/b.ts");
  });

  it("says when trashing failed", async () => {
    const { ws } = makeWorkspace({}, { deleteEntry: vi.fn(async () => Promise.reject("busy")) });
    await ws.deleteFromTree("/r/a.ts", false);
    expect(ws.toast).toBe("Couldn't move a.ts to the Trash: busy");
  });
});

describe("sending to a session", () => {
  const session = { folder: "/r" } as never;

  it("sends the picked lines, else the shown file", () => {
    const send = vi.fn(() => "Claude");
    const { ws } = makeWorkspace({ activeSession: vi.fn(() => session), send });
    ws.selected = "/r/a.ts";
    ws.sendCurrent();
    expect(send).toHaveBeenLastCalledWith("@a.ts ");
    ws.picked = { path: "/r/a.ts", start: 3, end: 5, text: "x" };
    ws.sendCurrent();
    expect(send).toHaveBeenLastCalledWith("@a.ts#L3-5 ");
    expect(ws.toast).toBe("Sent to Claude");
  });

  it("says when no session runs", () => {
    const { ws } = makeWorkspace();
    ws.sendToSession("/r/a.ts");
    expect(ws.toast).toBe("No running session to send to");
  });

  it("drops a pick from another file", () => {
    const { ws } = makeWorkspace();
    ws.selected = "/r/b.ts";
    ws.picked = { path: "/r/a.ts", start: null, end: null, text: "x" };
    ws.dropStalePick();
    expect(ws.picked).toBeNull();
  });

  it("⌘E on a file that can't be edited says so", () => {
    const { ws } = makeWorkspace({ beginEdit: vi.fn(() => false) });
    ws.editShown();
    expect(ws.toast).toBeNull();
    ws.selected = "/r/a.png";
    ws.editShown();
    expect(ws.toast).toBe("This file can't be edited here");
  });

  it("toasts go away after a while", () => {
    const { ws } = makeWorkspace();
    ws.flash("hi", 1000);
    vi.advanceTimersByTime(999);
    expect(ws.toast).toBe("hi");
    vi.advanceTimersByTime(1);
    expect(ws.toast).toBeNull();
  });
});

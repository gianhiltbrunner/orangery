// @vitest-environment happy-dom
import { ask } from "@tauri-apps/plugin-dialog";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { deleteEntry, deleteQuestion, removes } from "./delete-entry";

vi.mock("@tauri-apps/plugin-dialog", () => ({ ask: vi.fn() }));
const askMock = vi.mocked(ask);

let deleted: string[];
let failWith: string | null;

beforeEach(() => {
  deleted = [];
  failWith = null;
  askMock.mockReset();
  mockIPC((cmd, args) => {
    if (cmd !== "delete_path") return;
    if (failWith) throw failWith;
    deleted.push((args as { path: string }).path);
  });
});

afterEach(() => clearMocks());

describe("deleteEntry", () => {
  it("asks first; cancelling deletes nothing", async () => {
    askMock.mockResolvedValueOnce(false);
    expect(await deleteEntry("/r/a.ts", false, "/r/a.ts", false)).toBe("cancelled");
    expect(deleted).toEqual([]);
    expect(askMock).toHaveBeenCalledWith("Move 'a.ts' to the Trash?", expect.objectContaining({ kind: "warning" }));
  });

  it("confirming moves the file to the Trash and closes it if it was shown", async () => {
    askMock.mockResolvedValue(true);
    expect(await deleteEntry("/r/a.ts", false, "/r/a.ts", false)).toEqual({ clearPreview: true });
    expect(await deleteEntry("/r/b.ts", false, "/r/a.ts", false)).toEqual({ clearPreview: false });
    expect(await deleteEntry("/r/c.ts", false, null, false)).toEqual({ clearPreview: false });
    expect(deleted).toEqual(["/r/a.ts", "/r/b.ts", "/r/c.ts"]);
  });

  it("deleting a folder closes a file shown from inside it", async () => {
    askMock.mockResolvedValue(true);
    expect(await deleteEntry("/r/src", true, "/r/src/lib/a.ts", false)).toEqual({ clearPreview: true });
    // A sibling whose name only starts the same stays open.
    expect(await deleteEntry("/r/src", true, "/r/src-old/a.ts", false)).toEqual({ clearPreview: false });
    expect(askMock.mock.calls[0][0]).toBe("Move the folder 'src' and everything in it to the Trash?");
    expect(deleted).toEqual(["/r/src", "/r/src"]);
  });

  it("warns about unsaved edits only when the edited file goes too", async () => {
    askMock.mockResolvedValue(false);
    await deleteEntry("/r/src", true, "/r/src/a.ts", true);
    await deleteEntry("/r/b.ts", false, "/r/src/a.ts", true);
    expect(askMock.mock.calls[0][0]).toContain("unsaved changes");
    expect(askMock.mock.calls[1][0]).not.toContain("unsaved changes");
  });

  it("passes failures on", async () => {
    askMock.mockResolvedValue(true);
    failWith = "permission denied";
    await expect(deleteEntry("/r/a.ts", false, null, false)).rejects.toThrow("permission denied");
  });
});

describe("removes / deleteQuestion", () => {
  it("matches the file itself and anything under a folder (both separators)", () => {
    expect(removes("/r/a", "/r/a")).toBe(true);
    expect(removes("/r/a", "/r/a/b/c.ts")).toBe(true);
    expect(removes("C:\\r\\a", "C:\\r\\a\\b.ts")).toBe(true);
    expect(removes("/r/a", "/r/ab")).toBe(false);
    expect(removes("/r/a", null)).toBe(false);
  });

  it("names files and folders", () => {
    expect(deleteQuestion("/r/x.md", false)).toBe("Move 'x.md' to the Trash?");
    expect(deleteQuestion("/r/dir/", true)).toBe("Move the folder 'dir' and everything in it to the Trash?");
  });
});

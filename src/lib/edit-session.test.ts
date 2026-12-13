import { describe, expect, it, vi } from "vitest";
import { EditSession } from "./edit-session.svelte";
import type { WriteResult } from "./ipc";

const disk = (text: string, token: string) => ({ text, token });

describe("EditSession", () => {
  it("is dirty only while the buffer differs from the loaded text", () => {
    const s = new EditSession("/r/a.txt", disk("one", "t1"));
    expect(s.dirty).toBe(false);
    s.text = "two";
    expect(s.dirty).toBe(true);
    s.text = "one";
    expect(s.dirty).toBe(false);
  });

  it("follows the disk when there are no edits", async () => {
    const s = new EditSession("/r/a.txt", disk("one", "t1"));
    await s.diskChanged(disk("agent", "t2"));
    expect([s.text, s.token, s.generation, s.conflict]).toEqual(["agent", "t2", 1, null]);
  });

  it("flags a conflict instead of clobbering edits", async () => {
    const s = new EditSession("/r/a.txt", disk("one", "t1"));
    s.text = "mine";
    await s.diskChanged(disk("agent", "t2"));
    expect(s.text).toBe("mine");
    expect(s.conflict).toEqual(disk("agent", "t2"));
    s.reload();
    expect([s.text, s.token, s.conflict, s.dirty]).toEqual(["agent", "t2", null, false]);
  });

  it("ignores its own save and identical content", async () => {
    const s = new EditSession("/r/a.txt", disk("one", "t1"));
    s.text = "two";
    await s.diskChanged(disk("one", "t1"));
    expect(s.conflict).toBeNull();
    await s.diskChanged(disk("two", "t9"));
    expect([s.conflict, s.dirty, s.token]).toEqual([null, false, "t9"]);
  });

  it("reports a deleted file as a conflict", async () => {
    const s = new EditSession("/r/a.txt", disk("one", "t1"));
    await s.diskChanged("deleted");
    expect(s.conflict).toBe("deleted");
  });

  it("saves against the loaded token and adopts the new one", async () => {
    const s = new EditSession("/r/a.txt", disk("one", "t1"));
    s.text = "two";
    const write = vi.fn(async (): Promise<WriteResult> => ({ status: "saved", token: "t2" }));
    expect(await s.save(write)).toBe(true);
    expect(write).toHaveBeenCalledWith("/r/a.txt", "two", "t1");
    expect([s.dirty, s.token, s.saving]).toEqual([false, "t2", false]);
  });

  it("waits for a save before judging a watcher event", async () => {
    const s = new EditSession("/r/a.txt", disk("one", "t1"));
    s.text = "two";
    let resolve!: (r: WriteResult) => void;
    const saved = s.save(() => new Promise((r) => (resolve = r)));
    // The watcher reports our own write before the command returns.
    const seen = s.diskChanged(disk("two", "t2"));
    resolve({ status: "saved", token: "t2" });
    await Promise.all([saved, seen]);
    expect([s.conflict, s.dirty]).toEqual([null, false]);
  });

  it("refuses on a conflict and overwrites only the version it has seen", async () => {
    const s = new EditSession("/r/a.txt", disk("one", "t1"));
    s.text = "mine";
    expect(await s.save(async () => ({ status: "conflict" }))).toBe(false);
    expect(s.dirty).toBe(true);

    s.conflict = disk("agent", "t2");
    const write = vi.fn(async (): Promise<WriteResult> => ({ status: "saved", token: "t3" }));
    await s.save(write, true);
    expect(write).toHaveBeenCalledWith("/r/a.txt", "mine", "t2");
    expect([s.conflict, s.dirty]).toEqual([null, false]);

    s.text = "again";
    s.conflict = "deleted";
    await s.save(write, true);
    expect(write).toHaveBeenLastCalledWith("/r/a.txt", "again", null);
  });
});

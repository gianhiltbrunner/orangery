import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Coalescer, indexChanges } from "./git-status.svelte";

describe("indexChanges", () => {
  it("maps files and marks every folder below the root that holds a change", () => {
    const { files, dirs } = indexChanges("/r", [
      { path: "/r/src/lib/a.ts", status: "modified", oldPath: null },
      { path: "/r/src/b.ts", status: "untracked", oldPath: null },
      { path: "/r/top.md", status: "deleted", oldPath: null },
    ]);
    expect(files.get("/r/src/lib/a.ts")).toBe("modified");
    expect(files.get("/r/top.md")).toBe("deleted");
    expect([...dirs].sort()).toEqual(["/r/src", "/r/src/lib"]);
  });
});

describe("Coalescer", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("runs once per delay however often it is scheduled", async () => {
    const run = vi.fn(() => Promise.resolve());
    const c = new Coalescer(run, 100);
    for (let i = 0; i < 10; i++) {
      c.schedule();
      await vi.advanceTimersByTimeAsync(20);
    }
    // A steady stream still runs every 100 ms rather than waiting for quiet.
    expect(run).toHaveBeenCalledTimes(2);
    await vi.advanceTimersByTimeAsync(200);
    expect(run).toHaveBeenCalledTimes(2);
  });

  it("queues one more run when scheduled during a run, never overlapping", async () => {
    let finish!: () => void;
    const run = vi.fn(() => new Promise<void>((r) => (finish = r)));
    const c = new Coalescer(run, 100);
    c.schedule();
    await vi.advanceTimersByTimeAsync(100);
    expect(run).toHaveBeenCalledTimes(1);
    c.schedule();
    c.schedule();
    await vi.advanceTimersByTimeAsync(500);
    expect(run).toHaveBeenCalledTimes(1);
    finish();
    // That run took 500 ms, so the next one waits 1000 ms.
    await vi.advanceTimersByTimeAsync(999);
    expect(run).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(1);
    expect(run).toHaveBeenCalledTimes(2);
  });

  it("waits twice as long as the last run took, never less than the delay", async () => {
    const run = vi.fn(() => new Promise<void>((r) => setTimeout(r, 300)));
    const c = new Coalescer(run, 400);
    expect(c.delay).toBe(400);
    c.schedule();
    await vi.advanceTimersByTimeAsync(400 + 300);
    expect(run).toHaveBeenCalledTimes(1);
    expect(c.delay).toBe(600);
    c.schedule();
    await vi.advanceTimersByTimeAsync(599);
    expect(run).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(1);
    expect(run).toHaveBeenCalledTimes(2);
    // A fast run brings it back to the floor.
    run.mockImplementation(() => Promise.resolve());
    await vi.advanceTimersByTimeAsync(300);
    c.schedule();
    await vi.advanceTimersByTimeAsync(600);
    expect(run).toHaveBeenCalledTimes(3);
    expect(c.delay).toBe(400);
  });

  it("cancel drops a pending run", async () => {
    const run = vi.fn(() => Promise.resolve());
    const c = new Coalescer(run, 100);
    c.schedule();
    c.cancel();
    await vi.advanceTimersByTimeAsync(200);
    expect(run).not.toHaveBeenCalled();
  });
});

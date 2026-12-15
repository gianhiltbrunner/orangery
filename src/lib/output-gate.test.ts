import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { OutputGate } from "./output-gate";

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

describe("output gate", () => {
  it("writes a shown terminal's output at once", () => {
    const gate = new OutputGate(100, 16);
    const write = vi.fn();
    gate.push(1, 50, true, write);
    expect(write).toHaveBeenCalledTimes(1);
  });

  it("parses hidden output on a shared budget, round-robin, in order", () => {
    const gate = new OutputGate(100, 16);
    const log: string[] = [];
    for (const n of [1, 2, 3]) gate.push(1, 40, false, () => log.push(`a${n}`));
    for (const n of [1, 2]) gate.push(2, 40, false, () => log.push(`b${n}`));
    expect(log).toEqual([]);
    vi.advanceTimersByTime(16);
    // 100 bytes: a1, b1, a2 (the last one may go over).
    expect(log).toEqual(["a1", "b1", "a2"]);
    vi.advanceTimersByTime(16);
    expect(log).toEqual(["a1", "b1", "a2", "b2", "a3"]);
    expect(gate.queued(1) + gate.queued(2)).toBe(0);
  });

  it("writes what's queued first when a hidden terminal is shown, keeping the order", () => {
    const gate = new OutputGate(1, 16);
    const log: string[] = [];
    gate.push(1, 10, false, () => log.push("old1"));
    gate.push(1, 10, false, () => log.push("old2"));
    gate.push(1, 10, true, () => log.push("new"));
    expect(log).toEqual(["old1", "old2", "new"]);
    vi.advanceTimersByTime(100);
    expect(log).toHaveLength(3);
  });

  it("flushes on demand (the process exited) and drops a gone terminal's output", () => {
    const gate = new OutputGate(1, 16);
    const log: string[] = [];
    gate.push(1, 10, false, () => log.push("a"));
    gate.push(2, 10, false, () => log.push("b"));
    gate.flush(1);
    gate.drop(2);
    vi.advanceTimersByTime(100);
    expect(log).toEqual(["a"]);
  });
});

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Throttle } from "./throttle";

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

describe("Throttle", () => {
  it("runs the first call at once and folds the rest into one trailing run", () => {
    const fn = vi.fn();
    const t = new Throttle(fn, 400);
    t.call();
    expect(fn).toHaveBeenCalledTimes(1);
    t.call();
    t.call();
    vi.advanceTimersByTime(399);
    expect(fn).toHaveBeenCalledTimes(1);
    vi.advanceTimersByTime(1);
    expect(fn).toHaveBeenCalledTimes(2);
    // Nothing more came: no extra run, and the next call is leading again.
    vi.advanceTimersByTime(1000);
    expect(fn).toHaveBeenCalledTimes(2);
    t.call();
    expect(fn).toHaveBeenCalledTimes(3);
  });

  it("runs at most once per delay under a steady stream", () => {
    const fn = vi.fn();
    const t = new Throttle(fn, 400);
    for (let ms = 0; ms < 2000; ms += 75) {
      t.call();
      vi.advanceTimersByTime(75);
    }
    vi.advanceTimersByTime(400);
    expect(fn.mock.calls.length).toBeGreaterThanOrEqual(5);
    expect(fn.mock.calls.length).toBeLessThanOrEqual(7);
  });

  it("cancel drops the trailing run and makes the next call immediate", () => {
    const fn = vi.fn();
    const t = new Throttle(fn, 400);
    t.call();
    t.call();
    t.cancel();
    vi.advanceTimersByTime(1000);
    expect(fn).toHaveBeenCalledTimes(1);
    t.call();
    expect(fn).toHaveBeenCalledTimes(2);
  });
});

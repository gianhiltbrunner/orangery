// Timing hooks for perf runs (ORANGERY_PERF, see docs/PERFORMANCE.md). The
// Rust side injects `__ORANGERY_PERF__` only in that mode; otherwise every hook
// is a single falsy check and the scenario code is never loaded.

import type { Terminal } from "@xterm/xterm";

export const perfOn = typeof window !== "undefined" && "__ORANGERY_PERF__" in window;

/** Epoch-ms timestamps, first occurrence only. */
export const marks: Record<string, number> = {};

export const now = () => performance.timeOrigin + performance.now();

export function mark(name: string) {
  if (perfOn && !(name in marks)) marks[name] = now();
}

/** Live terminals by session key, for the scenario to drive and observe. */
export const terminals = new Map<number, { term: Terminal; ptyId: () => number | null }>();
/** Called with every output batch while a scenario listens. */
export const outputTaps = new Set<(session: number, bytes: Uint8Array) => void>();

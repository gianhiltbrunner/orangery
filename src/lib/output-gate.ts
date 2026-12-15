// Terminal output for hidden tabs is parsed on a budget, so tabs flooding
// output in the background can't starve the active one. The page has one
// JavaScript thread: with every byte parsed as fast as it arrives, five busy
// tabs kept it at 100 % and typing in the visible tab stopped showing up.
//
// The active terminal writes at once. Hidden ones queue their output and
// share HIDDEN_BYTES_PER_TICK per TICK_MS, round-robin. Queued output isn't
// acknowledged to the pty yet (flow control), so a flooding program is paced
// instead of filling memory. Everything is still parsed, in order: bells,
// notifications and titles in hidden tabs still fire, at most a little later.

/** About 8 MB/s for all hidden tabs together; agents print far less. */
export const HIDDEN_BYTES_PER_TICK = 128 * 1024;
export const TICK_MS = 16;

type Chunk = { size: number; write: () => void };

export class OutputGate {
  private queues = new Map<number, Chunk[]>();
  private order: number[] = [];
  private next = 0;
  private timer: ReturnType<typeof setTimeout> | undefined;

  constructor(
    private budget = HIDDEN_BYTES_PER_TICK,
    private tick = TICK_MS,
  ) {}

  /**
   * Output for terminal `key`: `write` parses it into xterm (and acks it
   * once parsed). Runs now if the terminal is shown and has nothing queued,
   * else when the hidden budget allows.
   */
  push(key: number, size: number, shown: boolean, write: () => void) {
    const queue = this.queues.get(key);
    if (shown && !queue?.length) return write();
    if (shown) {
      this.flush(key);
      return write();
    }
    if (queue) queue.push({ size, write });
    else {
      this.queues.set(key, [{ size, write }]);
      this.order.push(key);
    }
    this.schedule();
  }

  /** Writes everything queued for `key` now (it was shown, or its process ended). */
  flush(key: number) {
    const queue = this.queues.get(key);
    this.forget(key);
    for (const c of queue ?? []) c.write();
  }

  /** Drops what's queued for `key` (its terminal is gone). */
  drop(key: number) {
    this.forget(key);
  }

  /** Bytes waiting for `key`. */
  queued(key: number) {
    return (this.queues.get(key) ?? []).reduce((n, c) => n + c.size, 0);
  }

  private forget(key: number) {
    if (!this.queues.delete(key)) return;
    const i = this.order.indexOf(key);
    this.order.splice(i, 1);
    if (i < this.next) this.next--;
  }

  private schedule() {
    this.timer ??= setTimeout(() => this.drain(), this.tick);
  }

  /** One tick: up to the budget, one chunk per hidden terminal in turn. */
  private drain() {
    this.timer = undefined;
    let left = this.budget;
    while (left > 0 && this.order.length > 0) {
      if (this.next >= this.order.length) this.next = 0;
      const key = this.order[this.next];
      const queue = this.queues.get(key)!;
      const chunk = queue.shift()!;
      if (queue.length === 0) this.forget(key);
      else this.next++;
      left -= chunk.size;
      chunk.write();
    }
    if (this.order.length > 0) this.schedule();
  }
}

/** The one gate all terminals share. */
export const outputGate = new OutputGate();

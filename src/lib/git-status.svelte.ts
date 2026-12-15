import { listen } from "@tauri-apps/api/event";
import { gitStatus, type GitChange, type GitStatus } from "./ipc";
import { dirname } from "./paths";

/**
 * How long file changes are coalesced before git status runs again, at least:
 * in a big repository it waits twice as long as the last run took.
 */
const REFRESH_DELAY = 400;

export const statusLetter: Record<GitStatus, string> = {
  modified: "M",
  added: "A",
  deleted: "D",
  untracked: "U",
  renamed: "R",
};

/** Changed files by path, and every folder below `root` that contains one. */
export function indexChanges(root: string, changes: GitChange[]) {
  const files = new Map<string, GitStatus>();
  const dirs = new Set<string>();
  for (const c of changes) {
    files.set(c.path, c.status);
    for (let d = dirname(c.path); d.length > root.length && d.startsWith(root) && !dirs.has(d); d = dirname(d)) {
      dirs.add(d);
    }
  }
  return { files, dirs };
}

/**
 * Runs `run` at most once per `delay` however often `schedule` is called, and
 * never twice at once: a call during a run queues one more run after it.
 * Unlike a plain debounce, a steady stream of calls can't postpone it forever.
 * The delay adapts to slow runs: max(`delay`, 2 × the last run's duration),
 * so a slow `git status` can't keep a core busy.
 */
export class Coalescer {
  #timer: ReturnType<typeof setTimeout> | undefined;
  #running = false;
  #again = false;
  #run: () => Promise<unknown>;
  #delay: number;
  #lastDuration = 0;

  constructor(run: () => Promise<unknown>, delay: number) {
    this.#run = run;
    this.#delay = delay;
  }

  schedule() {
    if (this.#running) {
      this.#again = true;
    } else if (this.#timer === undefined) {
      this.#timer = setTimeout(() => this.#fire(), this.delay);
    }
  }

  /** The wait before the next run. */
  get delay() {
    return Math.max(this.#delay, 2 * this.#lastDuration);
  }

  cancel() {
    clearTimeout(this.#timer);
    this.#timer = undefined;
    this.#again = false;
  }

  async #fire() {
    this.#timer = undefined;
    this.#running = true;
    const started = performance.now();
    try {
      await this.#run();
    } catch {
      // The next change tries again.
    } finally {
      this.#lastDuration = performance.now() - started;
      this.#running = false;
      if (this.#again) {
        this.#again = false;
        this.schedule();
      }
    }
  }
}

/** Uncommitted changes in the open folder, shared by the tree and the preview. */
export class GitState {
  files = $state.raw(new Map<string, GitStatus>());
  dirs = $state.raw(new Set<string>());
  /** Bumped after every refresh, so diffs can reload after a commit. */
  tick = $state(0);
  #root: string | null = null;
  #refresher = new Coalescer(() => this.refresh(), REFRESH_DELAY);

  status(path: string): GitStatus | null {
    return this.files.get(path) ?? null;
  }

  async refresh() {
    const root = this.#root;
    if (!root) return;
    const changes = await gitStatus();
    if (root !== this.#root) return;
    ({ files: this.files, dirs: this.dirs } = indexChanges(root, changes));
    this.tick++;
  }

  /** Call after file-system changes; runs git at most every REFRESH_DELAY (or longer, see Coalescer). */
  schedule() {
    this.#refresher.schedule();
  }

  /** Tracks `root` now and on commits/checkouts; returns the cleanup. */
  open(root: string) {
    this.#root = root;
    this.files = new Map();
    this.dirs = new Set();
    this.refresh().catch(() => {});
    const unlisten = listen("git-changed", () => this.schedule());
    return () => {
      if (this.#root === root) this.#root = null;
      this.#refresher.cancel();
      unlisten.then((f) => f());
    };
  }
}

export const git = new GitState();

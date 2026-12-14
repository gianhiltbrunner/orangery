import type { Session } from "./session-store.svelte";

/** A work tree of the open folder's repository, as `git_worktrees` returns it. */
export interface Worktree {
  path: string;
  /** Branch without `refs/heads/`; null when detached. */
  branch: string | null;
  /** The repository's main checkout. */
  main: boolean;
}

export interface WorktreeEntry extends Worktree {
  /** The open folder. */
  current: boolean;
  /** Sessions open in this work tree (any state but exited). */
  sessions: number;
  busy: number;
  attention: number;
}

/**
 * Work trees for the switcher: those with open sessions first, then the
 * rest, each group in git's order (main first).
 */
export function orderWorktrees(list: Worktree[], sessions: Session[], root: string | null): WorktreeEntry[] {
  const entries = list.map((w) => {
    const here = sessions.filter((s) => s.folder === w.path && s.status !== "exited");
    return {
      ...w,
      current: w.path === root,
      sessions: here.length,
      busy: here.filter((s) => s.started && s.status === "busy").length,
      attention: here.filter((s) => s.started && s.status === "attention").length,
    };
  });
  return [...entries.filter((e) => e.sessions > 0), ...entries.filter((e) => e.sessions === 0)];
}

/** "main", the branch, or "detached". */
export const worktreeLabel = (w: Worktree) => w.branch ?? "detached";

export function worktreeSummary(w: WorktreeEntry) {
  if (!w.sessions) return "no sessions";
  const parts = [`${w.sessions} session${w.sessions === 1 ? "" : "s"}`];
  if (w.busy) parts.push(`${w.busy} working`);
  if (w.attention) parts.push(`${w.attention} need${w.attention === 1 ? "s" : ""} you`);
  return parts.join(" · ");
}

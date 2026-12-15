import type { Entry } from "./ipc";
import { isInside } from "./reveal.svelte";

/** Rows a folder shows at first; "Show more" adds this many again. */
export const TREE_PAGE = 500;

/**
 * Shared by the tree's folders: how many are expanded (for the Collapse all
 * button) and a generation that every folder closes on when it changes.
 */
export class TreeState {
  /** Expanded folders that are mounted. */
  expanded = $state(0);
  /** Bumped by `collapseAll`; folders close when it changes. */
  generation = $state(0);

  collapseAll() {
    this.generation++;
  }
}

export const tree = new TreeState();

/**
 * The number of `entries` to render: at least `limit`, extended to show the
 * entry that is or contains `target` (a revealed file far down a big folder).
 */
export function fitLimit(entries: Entry[], limit: number, target: string | null) {
  if (!target || entries.length <= limit) return limit;
  const i = entries.findIndex((e) => e.path === target || (e.isDir && isInside(target, e.path)));
  return i < limit ? limit : Math.ceil((i + 1) / TREE_PAGE) * TREE_PAGE;
}

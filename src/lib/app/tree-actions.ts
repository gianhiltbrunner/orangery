/** The file tree's right-click menu and delete key, read from its rows (buttons titled with their path). */
import { dirname } from "../paths";
import { isTreeDelete } from "../shortcuts";
import type { TreeMenuAt } from "../TreeMenu.svelte";

/** The tree row an event happened on: its path, and whether it's a folder (folders have aria-expanded). */
export function treeRow(target: EventTarget | null): { path: string; isDir: boolean } | null {
  const row = (target as Element | null)?.closest?.<HTMLElement>("button.row");
  if (!row?.title) return null;
  return { path: row.title, isDir: row.hasAttribute("aria-expanded") };
}

/** Where the menu opens and what it acts on: a row, or the empty area (the root). A file's new siblings go in its folder. */
export function treeMenuAt(target: EventTarget | null, x: number, y: number, root: string): TreeMenuAt {
  const row = treeRow(target);
  if (!row) return { x, y, path: null, dir: root, isDir: true };
  return { x, y, path: row.path, dir: row.isDir ? row.path : dirname(row.path), isDir: row.isDir };
}

/** The row ⌘⌫ (Delete elsewhere) deletes, or null. */
export function treeDeleteTarget(e: KeyboardEvent, mac?: boolean) {
  return isTreeDelete(e, mac) ? treeRow(e.target) : null;
}

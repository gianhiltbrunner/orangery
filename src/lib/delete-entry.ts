import { ask } from "@tauri-apps/plugin-dialog";
import { deletePath } from "./ipc";
import { basename } from "./paths";
import { isInside } from "./reveal.svelte";

/** True if deleting `path` takes `shown` (the previewed file) with it. */
export const removes = (path: string, shown: string | null) =>
  shown !== null && (shown === path || isInside(shown, path));

/** The question asked before moving `path` to the Trash. */
export function deleteQuestion(path: string, isDir: boolean, unsaved = false) {
  const name = basename(path);
  const q = isDir ? `Move the folder '${name}' and everything in it to the Trash?` : `Move '${name}' to the Trash?`;
  return unsaved ? `${q}\n\nYour unsaved changes to the open file will be lost.` : q;
}

/**
 * Asks, then moves `path` to the Trash. "cancelled" if the user said no;
 * throws if trashing failed. `clearPreview` says whether the previewed file
 * (`shown`) went with it. The watcher refreshes the tree and git markers.
 */
export async function deleteEntry(
  path: string,
  isDir: boolean,
  shown: string | null,
  unsaved: boolean,
  deps = { ask, deletePath },
): Promise<"cancelled" | { clearPreview: boolean }> {
  const clearPreview = removes(path, shown);
  const ok = await deps.ask(deleteQuestion(path, isDir, clearPreview && unsaved), {
    title: isDir ? "Delete folder" : "Delete file",
    kind: "warning",
    okLabel: "Move to Trash",
    cancelLabel: "Cancel",
  });
  if (!ok) return "cancelled";
  await deps.deletePath(path);
  return { clearPreview };
}

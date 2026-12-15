/**
 * Saving and restoring a window's tabs and shown file. Each window has its
 * own state file (`sessions`, `sessions-win-2`, …); a window the user closes
 * forgets its tabs.
 */
import { forgetWindow, loadState, mcpRunning, saveState, type StateName } from "../ipc";
import { mark } from "../perf";
import { parseSaved } from "../session-store.svelte";
import { upgradeSnapshot } from "../settings.svelte";
import { load } from "../storage";
import type { Workspace } from "./workspace.svelte";

/** The state file of the window labelled `label`. */
export const stateNameFor = (label: string) => (label === "main" ? "sessions" : `sessions-${label}`) as StateName;

export const restoreDeps = { loadState, mcpRunning, lastRoot: () => load<string | null>("lastRoot", null), mark };

/**
 * Loads settings and the saved tabs, then opens the folder, then the file
 * that was shown (if it's in that folder), then the startup profile if no
 * tab is left. `ready` comes last: saving starts only then.
 */
export async function restore(
  ws: Workspace,
  opts: { isMain: boolean; stateName: StateName; applyAppearance: () => void },
  deps = restoreDeps,
) {
  const { store, settings } = ws;
  // Independent reads: run them together.
  const state = deps.loadState(opts.stateName);
  state.catch(() => {});
  const [, running] = await Promise.all([settings.load(), deps.mcpRunning().catch(() => false)]);
  settings.mcpRunning = running;
  deps.mark("settings_loaded");
  opts.applyAppearance();
  let saved = null;
  try {
    saved = parseSaved(await state);
  } catch {
    // Start fresh rather than fail on a damaged sessions file.
  }
  // A new window (New Window) starts empty.
  if (!opts.isMain && !saved) {
    store.setCurrent(null);
    ws.ready = true;
    return;
  }
  if (saved) {
    // Tabs keep a copy of the profile they were opened with; bring copies
    // of old built-in defaults up to date (e.g. resume's fresh-start fallback).
    saved.sessions = saved.sessions.map((s) => ({ ...s, profile: upgradeSnapshot(s.profile, !s.tabId) }));
    store.restore(saved);
  }
  // Older builds kept the last folder in localStorage.
  const last = saved?.root ?? (opts.isMain ? deps.lastRoot() : null);
  if (last && settings.reopenLastFolder) await ws.setRoot(last);
  // The file that was open, if it's in this folder (the preview checks again).
  const file = saved?.file;
  const base = ws.root?.replace(/[\\/]+$/, "");
  if (base && file && (file.startsWith(`${base}/`) || file.startsWith(`${base}\\`))) ws.openFile(file);
  deps.mark("root_opened");
  if (!ws.root) store.setCurrent(null);
  if (store.visible.length === 0) ws.openStartup();
  ws.ready = true;
}

/** Saves the window's state 300 ms after the last change, until the window closes. */
export class StateSaver {
  #timer: ReturnType<typeof setTimeout> | undefined;
  #closed = false;

  constructor(
    private name: StateName,
    private save: (name: StateName, value: unknown) => Promise<void> = saveState,
    private delay = 300,
  ) {}

  get closed() {
    return this.#closed;
  }

  schedule(state: unknown) {
    if (this.#closed) return;
    clearTimeout(this.#timer);
    this.#timer = setTimeout(() => this.save(this.name, state).catch(() => {}), this.delay);
  }

  /** The user is closing this window: its tabs aren't saved any more (a pending save is dropped). */
  close() {
    this.#closed = true;
    clearTimeout(this.#timer);
  }
}

/**
 * The window's close button (quitting doesn't come here): asks about unsaved
 * edits, then the window's tabs go with it. False if the user kept the window.
 */
export async function closeWindow(ws: Workspace, saver: StateSaver, forget: () => Promise<void> = forgetWindow) {
  if (!(await ws.canLeave())) return false;
  saver.close();
  await forget().catch(() => {});
  return true;
}

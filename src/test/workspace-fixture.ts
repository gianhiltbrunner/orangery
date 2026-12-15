import { vi } from "vitest";
import { SessionStore } from "../lib/session-store.svelte";
import { Settings } from "../lib/settings.svelte";
import { Workspace, type WorkspaceDeps, type WorkspaceViews } from "../lib/app/workspace.svelte";

/** A Workspace with real store and settings, and mocked views and IPC. */
export function makeWorkspace(views: Partial<WorkspaceViews> = {}, deps: Partial<WorkspaceDeps> = {}) {
  const store = new SessionStore();
  const settings = new Settings();
  const v = {
    canLeave: vi.fn(async () => true),
    hasUnsavedEdits: vi.fn(() => false),
    beginEdit: vi.fn(() => true),
    activeSession: vi.fn(() => null),
    send: vi.fn(() => null),
    reveal: vi.fn(),
    ...views,
  } satisfies WorkspaceViews;
  const d = {
    openRoot: vi.fn(async (p: string) => p),
    resolveFolder: vi.fn(async (p: string) => p),
    createFile: vi.fn(async (p: string) => p),
    editDone: vi.fn(async () => {}),
    deleteEntry: vi.fn(async () => ({ clearPreview: false }) as const),
    ...deps,
  } as WorkspaceDeps & Record<keyof WorkspaceDeps, ReturnType<typeof vi.fn>>;
  const ws = new Workspace(store, settings, v, d);
  return { ws, store, settings, views: v, deps: d };
}

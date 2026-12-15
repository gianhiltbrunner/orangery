/**
 * The window's state outside the components: the open folder, the shown file
 * and how it was opened, the selection to send, an agent's edit request, the
 * new-file prompt and the toast. App.svelte only lays it out and wires events.
 */
import { deleteEntry, removes } from "../delete-entry";
import { errorKind } from "../errors";
import { createFile, editDone, openRoot, resolveFolder, type Selection } from "../ipc";
import { basename, dirname } from "../paths";
import { mention, selectedLines } from "../selection";
import type { Session, SessionStore } from "../session-store.svelte";
import { sessionProfile, type Settings } from "../settings.svelte";

export type Lines = { start: number; end: number };

/** A file `orangery edit` (a session's $EDITOR) asked to edit, until the user is done. */
export interface AgentEdit {
  id: number;
  path: string;
  label: string;
}

/** The "new file" prompt: the folder it creates in, what's typed, and any error. */
export interface NewFilePrompt {
  dir: string;
  name: string;
  error: string | null;
}

/** What the workspace asks of the components (the preview, the sessions, the tree). */
export interface WorkspaceViews {
  /** False if the preview has unsaved edits the user wants to keep. */
  canLeave(): Promise<boolean>;
  hasUnsavedEdits(): boolean;
  /** ⌘E: false if the shown file can't be edited. */
  beginEdit(): boolean;
  activeSession(): Session | null;
  /** Types into the active session; its label, or null. */
  send(text: string): string | null;
  /** Expands the tree down to `path`. */
  reveal(path: string): void;
}

export const defaultDeps = { openRoot, resolveFolder, createFile, editDone, deleteEntry };
export type WorkspaceDeps = typeof defaultDeps;

export class Workspace {
  root = $state<string | null>(null);
  selected = $state<string | null>(null);
  /** Tabs restored and the startup profile opened. */
  ready = $state(false);
  error = $state<string | null>(null);
  /** Lines to highlight in the preview (from an agent's open_file). */
  highlight = $state<Lines | null>(null);
  /** "diff" when an agent asked to show a file's changes. */
  mode = $state<"file" | "diff">("file");
  /** Counts open requests, so a repeat request for the shown file still applies. */
  request = $state(0);
  /** Last selection made in the preview; kept when focus moves to a terminal. */
  picked = $state<Selection | null>(null);
  agentEdit = $state<AgentEdit | null>(null);
  /** Opens a file straight in the editor once it's shown (new files). */
  autoEdit = $state<{ path: string; n: number } | null>(null);
  newFile = $state<NewFilePrompt | null>(null);
  toast = $state<string | null>(null);

  constructor(
    readonly store: SessionStore,
    readonly settings: Settings,
    private views: WorkspaceViews,
    private deps: WorkspaceDeps = defaultDeps,
  ) {}

  /**
   * False if the preview has unsaved edits the user wants to keep. Every way
   * of leaving the open file (closing it, switching folders, closing the
   * window, quitting) goes through here; switching between files is handled
   * by the preview itself. A failing dialog never traps the user.
   */
  async canLeave() {
    try {
      return await this.views.canLeave();
    } catch {
      return true;
    }
  }

  /** Shows `path` in the tree and its sessions in the tab bar. */
  async setRoot(path: string) {
    // The open folder picked again (possibly via a symlink): nothing to do.
    const real = await this.deps.resolveFolder(path).catch(() => path);
    if (real === this.root) return;
    if (!(await this.canLeave())) return;
    try {
      this.root = await this.deps.openRoot(path);
      this.selected = null;
      this.error = null;
      if (!this.store.setCurrent(this.root) && this.ready) this.openStartup();
    } catch (e) {
      this.error = `Could not open ${path}: ${e}`;
    }
  }

  /** Opens the startup profile, if any, in the current folder. */
  openStartup() {
    const p = this.settings.startupProfile();
    if (!p) return;
    const opts = {
      requireSandbox: this.settings.requireSandbox,
      mcp: this.settings.mcpServer && this.settings.mcpRunning,
    };
    this.store.add(sessionProfile(p, opts), this.store.current);
  }

  /** Opens `path` from the tree: no reveal needed, the row is right there. */
  selectFile(path: string) {
    this.selected = path;
    this.highlight = null;
    this.mode = "file";
  }

  /** Opens a file on request (agent, Markdown link, new file) and reveals it in the tree. */
  openFile(path: string, lines: Lines | null = null, mode: "file" | "diff" = "file") {
    this.selected = path;
    this.highlight = lines;
    this.mode = mode;
    this.request++;
    this.views.reveal(path);
  }

  closeFile() {
    this.selected = null;
  }

  /** Shows `message` briefly at the bottom. */
  flash(message: string, ms = 2500) {
    this.toast = message;
    setTimeout(() => this.toast === message && (this.toast = null), ms);
  }

  /** ⌘E: edit the shown file. */
  editShown() {
    if (this.selected && !this.views.beginEdit()) this.flash("This file can't be edited here");
  }

  // ---- Sending to a session ----

  /** Types an @-mention of `path` (and lines) into the active session's prompt. */
  sendToSession(path: string, start?: number | null, end?: number | null) {
    const s = this.views.activeSession();
    if (!s) return this.flash("No running session to send to");
    const label = this.views.send(`${mention(path, s.folder, start, end)} `);
    if (label) this.flash(`Sent to ${label}`);
  }

  /** ⌘L: the picked lines, else the shown file. */
  sendCurrent() {
    if (this.picked) this.sendToSession(this.picked.path, this.picked.start, this.picked.end);
    else if (this.selected) this.sendToSession(this.selected);
  }

  /**
   * Tracks selections in the preview's scroll host. Selections elsewhere (e.g.
   * clicking into a terminal) keep the last one, so "explain this" still
   * knows what "this" is.
   */
  trackSelection(host: Element | null | undefined, sel: globalThis.Selection | null) {
    if (!host || !this.selected || !sel || !sel.anchorNode || !host.contains(sel.anchorNode)) return;
    if (sel.isCollapsed) {
      this.picked = null;
      return;
    }
    const code = host.querySelector(".code");
    const lines = code ? selectedLines(code) : null;
    this.picked = { path: this.selected, start: lines?.start ?? null, end: lines?.end ?? null, text: sel.toString() };
  }

  /** Opening a different file drops the old selection. */
  dropStalePick() {
    if (this.picked && this.picked.path !== this.selected) this.picked = null;
  }

  // ---- `orangery edit` ----

  /** Tells the waiting program the edit is done. */
  finishEdit(id: number) {
    this.deps.editDone(id).catch(() => {});
    if (this.agentEdit?.id === id) this.agentEdit = null;
  }

  /** A session's `orangery edit` (git commit, Claude's Ctrl+G, ...): open it in the editor. */
  beginAgentEdit(id: number, path: string, label: string) {
    if (this.agentEdit) this.finishEdit(this.agentEdit.id);
    if (!this.root) {
      this.finishEdit(id);
      return this.flash("Open a folder to edit files in Orangery");
    }
    this.agentEdit = { id, path, label };
    this.openFile(path);
  }

  /**
   * Leaving the file (another file, closed preview, other folder) ends the
   * edit, so a waiting program never hangs.
   */
  endEditIfLeft() {
    if (this.agentEdit && this.selected !== this.agentEdit.path) this.finishEdit(this.agentEdit.id);
  }

  // ---- The tree's file actions ----

  /** Asks for a name for a new file in `dir` (default: the shown file's folder, else the root). */
  startNewFile(dir?: string) {
    const root = this.root;
    if (!root) return this.flash("Open a folder first");
    const sel = this.selected;
    this.newFile = { dir: dir ?? (sel && sel.startsWith(root) ? dirname(sel) : root), name: "", error: null };
  }

  /** Creates the prompt's file and opens it for editing. */
  async createNewFile() {
    const prompt = this.newFile;
    const name = prompt?.name.trim();
    if (!prompt || !name) return;
    const sep = prompt.dir.includes("\\") ? "\\" : "/";
    try {
      const path = await this.deps.createFile(`${prompt.dir}${sep}${name}`);
      if (this.newFile === prompt) this.newFile = null;
      this.openFile(path);
      this.autoEdit = { path, n: (this.autoEdit?.n ?? 0) + 1 };
    } catch (e) {
      prompt.error = errorKind(e) === "exists" ? `${name} already exists` : String(e);
    }
  }

  /** Moves a file or folder to the Trash once the user agrees; closes it in the preview if it went with it. */
  async deleteFromTree(path: string, isDir: boolean) {
    try {
      const done = await this.deps.deleteEntry(path, isDir, this.selected, this.views.hasUnsavedEdits());
      // Unsaved edits were part of the question: closing the preview drops them.
      // (Checked again: another file may have been opened meanwhile.)
      if (done !== "cancelled" && removes(path, this.selected)) this.selected = null;
    } catch (e) {
      this.flash(`Couldn't move ${basename(path)} to the Trash: ${e}`, 6000);
    }
  }
}

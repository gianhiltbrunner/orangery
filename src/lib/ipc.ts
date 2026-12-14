import type { Worktree } from "./worktree-list";
import { Channel, convertFileSrc, invoke } from "@tauri-apps/api/core";

export interface Entry {
  name: string;
  path: string;
  isDir: boolean;
}

export interface TextFile {
  text: string;
  size: number;
  truncated: boolean;
  binary: boolean;
  /** Version on disk (mtime + size), passed back to `writeText`. */
  token: string;
}

export type WriteResult = { status: "saved"; token: string } | { status: "conflict" };

export type GitStatus = "modified" | "added" | "deleted" | "untracked" | "renamed";

export interface GitChange {
  path: string;
  status: GitStatus;
  oldPath: string | null;
}

export interface DiffLine {
  kind: "context" | "added" | "removed";
  /** 1-based; null on the side the line doesn't exist. */
  old: number | null;
  new: number | null;
  text: string;
}

export interface Hunk {
  oldStart: number;
  oldLines: number;
  newStart: number;
  newLines: number;
  lines: DiffLine[];
}

export interface FileDiff {
  /** null when the file has no uncommitted changes. */
  status: GitStatus | null;
  oldPath: string | null;
  binary: boolean;
  tooLarge: boolean;
  added: number;
  removed: number;
  hunks: Hunk[];
}

export const openRoot = (path: string) => invoke<string>("open_root", { path });
export const listDir = (path: string) => invoke<Entry[]>("list_dir", { path });
export const readText = (path: string) => invoke<TextFile>("read_text", { path });
/** `expected` null overwrites whatever is on disk. */
/** Opens another window with its own folder and tabs. */
export const newWindow = () => invoke<void>("new_window");
/** Creates an empty file (and missing folders) in the open folder; never replaces one. */
export const createFile = (path: string) => invoke<string>("create_file", { path });
export const writeText = (path: string, contents: string, expected: string | null) =>
  invoke<WriteResult>("write_text", { path, contents, expected });
export const gitStatus = () => invoke<GitChange[]>("git_status");
export const fileDiff = (path: string) => invoke<FileDiff>("file_diff", { path });
export const gitWorktrees = () => invoke<Worktree[]>("git_worktrees");
/** Light or dark Dock icon (macOS; a no-op elsewhere). */
export const setAppIcon = (light: boolean) => invoke<void>("set_app_icon", { light });
/** The user is done with a file `orangery edit` opened (lets `--wait` return). */
export const editDone = (id: number) => invoke<void>("edit_done", { id });

/** A sandboxed session: `sbx run --name <name> <agent> <folder> -- <args>`. */
export interface SandboxSpec {
  provider: "sbx";
  agent: string;
  args: string[];
  name: string;
  /** The agent's own network rules for this sandbox. */
  allow?: string[];
  deny?: string[];
  /** Bring Orangery's script, `$EDITOR` and token along (honoured while its MCP server runs). */
  inject?: boolean;
  /** Connect the agent to Orangery's MCP server. */
  mcp?: boolean;
  /** AWS through Orangery's signing proxy, as this host profile. */
  aws?: { profile: string; region: string } | null;
  /** More host folders, read-only unless `write`. */
  mounts?: { path: string; write: boolean }[];
}

/** Whether a Claude subscription login for sandboxes is stored. */
export const claudeLoginStatus = () => invoke<boolean>("claude_login_status");
/** Stores a token from `claude setup-token` (kept in a file only this user can read). */
export const claudeLoginSet = (token: string) => invoke<void>("claude_login_set", { token });
export const claudeLoginRemove = () => invoke<void>("claude_login_remove");

/** The host's AWS profiles (`aws configure list-profiles`). */
export const awsProfiles = () => invoke<string[]>("aws_profiles");

/** Creates a tab's sandbox with its agent's network rules, before attaching (slow the first time). */
export const sandboxPrepare = (spec: SandboxSpec, cwd: string) => invoke<void>("sandbox_prepare", { spec, cwd });
/** `sbx policy ls --json` (see `sbx-rules.ts`); an older sbx's table instead. */
export const sandboxPolicy = () => invoke<string>("sandbox_policy");
/** Allows or denies a host for every sandbox. */
export const sandboxPolicySet = (allow: boolean, host: string) => invoke<string>("sandbox_policy_set", { allow, host });
/** Drops a global network rule. */
export const sandboxPolicyRemove = (host: string) => invoke<string>("sandbox_policy_remove", { host });

export function ptySpawn(
  session: number,
  tabId: string,
  cwd: string | null,
  cols: number,
  rows: number,
  onData: (bytes: Uint8Array) => void,
  sandbox: SandboxSpec | null = null,
  claudeSession: string | null = null,
) {
  const channel = new Channel<ArrayBuffer>();
  channel.onmessage = (buf) => onData(new Uint8Array(buf));
  return invoke<number>("pty_spawn", { session, tabId, cwd, cols, rows, sandbox, claudeSession, onData: channel });
}

/** Which sandbox providers are installed (Orangery never installs one). */
export const sandboxStatus = () => invoke<{ sbx: string | null; sbxVersion: string | null }>("sandbox_status");
/** Lets one tab's sandbox reach `host` (the user allowed its agent's request). */
export const sandboxAllow = (name: string, host: string) => invoke<string>("sandbox_allow", { name, host });
/** Removes a closed tab's sandbox. */
export const sandboxRemove = (name: string) => invoke<void>("sandbox_remove", { name });
/** Whether Orangery's MCP server runs (it can be turned off in settings). */
export const mcpRunning = () => invoke<boolean>("mcp_running");

/** `sessions` is the main window's tabs, `sessions-win-<n>` another window's. */
export type StateName = "settings" | "sessions" | `sessions-win-${number}`;
export const loadState = (name: StateName) => invoke<unknown>("load_state", { name });
export const saveState = (name: StateName, value: unknown) =>
  invoke<void>("save_state", { name, value });

export interface Selection {
  path: string;
  /** 1-based, inclusive; null when the preview has no line numbers. */
  start: number | null;
  end: number | null;
  text: string;
}

export const resolveFolder = (path: string) => invoke<string>("resolve_folder", { path });
export const quitApp = () => invoke<void>("quit_app");

export const setSelection = (selection: Selection | null) => invoke<void>("set_selection", { selection });

/** URL for a file in the open folder, served by the app's `pwfile://` handler. */
export const fileUrl = (path: string) => convertFileSrc(path, "pwfile");
export const ptyWrite = (id: number, data: string) => invoke<void>("pty_write", { id, data });
export const ptyResize = (id: number, cols: number, rows: number) =>
  invoke<void>("pty_resize", { id, cols, rows });
export const ptyKill = (id: number) => invoke<void>("pty_kill", { id });

/** The user closes this window: forget its tabs, unless it's the last window. */
export const forgetWindow = () => invoke<void>("forget_window");

/** A web link the user clicked (http/https only), in the default browser. */
export function openLink(url: string) {
  if (!webLink(url)) return Promise.resolve();
  return invoke<void>("plugin:opener|open_url", { url });
}
/** Only http(s) URLs leave the terminal: never `file:`, app schemes or anything else. */
export function webLink(url: string) {
  try {
    const u = new URL(url);
    return (u.protocol === "https:" || u.protocol === "http:") && !!u.host;
  } catch {
    return false;
  }
}

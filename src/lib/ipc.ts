import type { Worktree } from "./worktree-list";
import type { ProviderId } from "./sandbox-providers";
import type { AwsRun } from "./aws-profiles";
import { Channel, convertFileSrc, invoke, type InvokeArgs } from "@tauri-apps/api/core";
import { toIpcError } from "./errors";

/** `invoke`, with a rejection turned into an `IpcError` (kind + message, see errors.ts). */
function call<T>(cmd: string, args?: InvokeArgs): Promise<T> {
  return invoke<T>(cmd, args).catch((e: unknown) => {
    throw toIpcError(e);
  });
}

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

export const openRoot = (path: string) => call<string>("open_root", { path });
export const listDir = (path: string) => call<Entry[]>("list_dir", { path });
export const readText = (path: string) => call<TextFile>("read_text", { path });
/** `expected` null overwrites whatever is on disk. */
/** Opens another window with its own folder and tabs. */
export const newWindow = () => call<void>("new_window");
/** Creates an empty file (and missing folders) in the open folder; never replaces one. */
export const createFile = (path: string) => call<string>("create_file", { path });
/** Moves a file or folder in the open folder to the Trash (never deletes it outright). */
export const deletePath = (path: string) => call<void>("delete_path", { path });
export const writeText = (path: string, contents: string, expected: string | null) =>
  call<WriteResult>("write_text", { path, contents, expected });
export const gitStatus = () => call<GitChange[]>("git_status");
export const fileDiff = (path: string) => call<FileDiff>("file_diff", { path });
export const gitWorktrees = () => call<Worktree[]>("git_worktrees");
/** Light or dark Dock icon (macOS; a no-op elsewhere). */
export const setAppIcon = (light: boolean) => call<void>("set_app_icon", { light });
/** The user is done with a file `orangery edit` opened (lets `--wait` return). */
export const editDone = (id: number) => call<void>("edit_done", { id });

/** A sandboxed session, run by `provider` (sbx: `sbx run --name <name> <agent> <folder> -- <args>`). */
export interface SandboxSpec {
  provider: ProviderId;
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
  /** AWS through Orangery's signing proxy, as these host profiles (Rust checks them again). */
  aws?: AwsRun | null;
  /** More host folders, read-only unless `write`. */
  mounts?: { path: string; write: boolean }[];
}

/** Whether `agent`'s subscription login for sandboxes is stored (agents.rs says which agents have one). */
export const agentLoginStatus = (agent: string) => call<boolean>("agent_login_status", { agent });
/** Stores a login token for `agent` in sandboxes (kept in a file only this user can read). */
export const agentLoginSet = (agent: string, token: string) => call<void>("agent_login_set", { agent, token });
export const agentLoginRemove = (agent: string) => call<void>("agent_login_remove", { agent });

/** The host's AWS profiles (`aws configure list-profiles`). */
export const awsProfiles = () => call<string[]>("aws_profiles");

/** Creates a tab's sandbox with its agent's network rules, before attaching (slow the first time). */
export const sandboxPrepare = (spec: SandboxSpec, cwd: string) => call<void>("sandbox_prepare", { spec, cwd });
/** A provider's global network rules (sbx: `sbx policy ls --json`, see `sbx-rules.ts`; an older sbx's table instead). */
export const sandboxPolicy = (provider: ProviderId) => call<string>("sandbox_policy", { provider });
/** Allows or denies a host for every sandbox of `provider`. */
export const sandboxPolicySet = (provider: ProviderId, allow: boolean, host: string) =>
  call<string>("sandbox_policy_set", { provider, allow, host });
/** Drops a global network rule. */
export const sandboxPolicyRemove = (provider: ProviderId, host: string) =>
  call<string>("sandbox_policy_remove", { provider, host });

export function ptySpawn(
  session: number,
  tabId: string,
  cwd: string | null,
  cols: number,
  rows: number,
  onData: (bytes: Uint8Array) => void,
  sandbox: SandboxSpec | null = null,
  conversation: string | null = null,
) {
  const channel = new Channel<ArrayBuffer>();
  channel.onmessage = (buf) => onData(new Uint8Array(buf));
  return call<number>("pty_spawn", { session, tabId, cwd, cols, rows, sandbox, conversation, onData: channel });
}

/** Whether a sandbox provider is installed (Orangery never installs one). */
export const sandboxStatus = (provider: ProviderId) =>
  call<{ sbx: string | null; sbxVersion: string | null }>("sandbox_status", { provider });
/** Lets one tab's sandbox reach `host` (the user allowed its agent's request). */
export const sandboxAllow = (provider: ProviderId, name: string, host: string) =>
  call<string>("sandbox_allow", { provider, name, host });
/** Removes a closed tab's sandbox. */
export const sandboxRemove = (provider: ProviderId, name: string) => call<void>("sandbox_remove", { provider, name });
/** Whether Orangery's MCP server runs (it can be turned off in settings). */
export const mcpRunning = () => call<boolean>("mcp_running");

/** `sessions` is the main window's tabs, `sessions-win-<n>` another window's. */
export type StateName = "settings" | "sessions" | `sessions-win-${number}`;
export const loadState = (name: StateName) => call<unknown>("load_state", { name });
export const saveState = (name: StateName, value: unknown) => call<void>("save_state", { name, value });

export interface Selection {
  path: string;
  /** 1-based, inclusive; null when the preview has no line numbers. */
  start: number | null;
  end: number | null;
  text: string;
}

export const resolveFolder = (path: string) => call<string>("resolve_folder", { path });
export const quitApp = () => call<void>("quit_app");

export const setSelection = (selection: Selection | null) => call<void>("set_selection", { selection });

/** URL for a file in the open folder, served by the app's `pwfile://` handler. */
export const fileUrl = (path: string) => convertFileSrc(path, "pwfile");
/** `agentAway`: written instead while the tab's agent doesn't have the terminal (its shell does, say). */
export const ptyWrite = (id: number, data: string, agentAway?: string) =>
  call<void>("pty_write", { id, data, ...(agentAway !== undefined && { agentAway }) });
export const ptyResize = (id: number, cols: number, rows: number) => call<void>("pty_resize", { id, cols, rows });
export const ptyKill = (id: number) => call<void>("pty_kill", { id });
/**
 * Flow control: `bytes` of the pty's output xterm has parsed. The backend
 * pauses a pty with too much unacknowledged output. A pty that's gone has
 * nothing to acknowledge, so errors are dropped.
 */
export const ptyAck = (id: number, bytes: number) => call<void>("pty_ack", { id, bytes }).catch(() => {});

/** The user closes this window: forget its tabs, unless it's the last window. */
export const forgetWindow = () => call<void>("forget_window");

/** A web link the user clicked (http/https only), in the default browser. */
export function openLink(url: string) {
  if (!webLink(url)) return Promise.resolve();
  return call<void>("plugin:opener|open_url", { url });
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
/** A requested quit was cancelled (the user kept unsaved edits). */
export const quitCancelled = () => call<void>("quit_cancelled");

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
}

export const openRoot = (path: string) => invoke<string>("open_root", { path });
export const listDir = (path: string) => invoke<Entry[]>("list_dir", { path });
export const readText = (path: string) => invoke<TextFile>("read_text", { path });

export function ptySpawn(
  session: number,
  cwd: string | null,
  cols: number,
  rows: number,
  onData: (bytes: Uint8Array) => void,
) {
  const channel = new Channel<ArrayBuffer>();
  channel.onmessage = (buf) => onData(new Uint8Array(buf));
  return invoke<number>("pty_spawn", { session, cwd, cols, rows, onData: channel });
}

export const loadState = (name: "settings" | "sessions") => invoke<unknown>("load_state", { name });
export const saveState = (name: "settings" | "sessions", value: unknown) =>
  invoke<void>("save_state", { name, value });

export interface Selection {
  path: string;
  /** 1-based, inclusive; null when the preview has no line numbers. */
  start: number | null;
  end: number | null;
  text: string;
}

export const setSelection = (selection: Selection | null) => invoke<void>("set_selection", { selection });

/** URL for a file in the open folder, served by the app's `pwfile://` handler. */
export const fileUrl = (path: string) => convertFileSrc(path, "pwfile");
export const ptyWrite = (id: number, data: string) => invoke<void>("pty_write", { id, data });
export const ptyResize = (id: number, cols: number, rows: number) =>
  invoke<void>("pty_resize", { id, cols, rows });
export const ptyKill = (id: number) => invoke<void>("pty_kill", { id });

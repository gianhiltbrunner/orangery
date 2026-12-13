import { Channel, invoke } from "@tauri-apps/api/core";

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

export function ptySpawn(cols: number, rows: number, onData: (bytes: Uint8Array) => void) {
  const channel = new Channel<ArrayBuffer>();
  channel.onmessage = (buf) => onData(new Uint8Array(buf));
  return invoke<number>("pty_spawn", { cols, rows, onData: channel });
}
export const ptyWrite = (id: number, data: string) => invoke<void>("pty_write", { id, data });
export const ptyResize = (id: number, cols: number, rows: number) =>
  invoke<void>("pty_resize", { id, cols, rows });
export const ptyKill = (id: number) => invoke<void>("pty_kill", { id });

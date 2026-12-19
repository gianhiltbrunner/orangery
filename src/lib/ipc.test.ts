// @vitest-environment happy-dom
import type { Channel } from "@tauri-apps/api/core";
import { clearMocks, mockConvertFileSrc, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { errorKind, IpcError } from "./errors";
import * as ipc from "./ipc";

let calls: [string, Record<string, unknown>][];

beforeEach(() => {
  calls = [];
  mockIPC((cmd, args) => {
    calls.push([cmd, args as Record<string, unknown>]);
    return cmd === "pty_spawn" ? 7 : null;
  });
});

afterEach(() => clearMocks());

describe("links", () => {
  it("open only http(s) addresses, through the opener plugin", async () => {
    await ipc.openLink("https://github.com/o/r/pull/82");
    await ipc.openLink("http://localhost:5173/");
    for (const bad of [
      "file:///etc/passwd",
      "javascript:alert(1)",
      "ssh://h",
      "x-apple.systempreferences:",
      "https://",
      "not a url",
    ]) {
      expect(ipc.webLink(bad)).toBe(false);
      await ipc.openLink(bad);
    }
    expect(calls).toEqual([
      ["plugin:opener|open_url", { url: "https://github.com/o/r/pull/82" }],
      ["plugin:opener|open_url", { url: "http://localhost:5173/" }],
    ]);
  });
});

describe("ipc wrappers", () => {
  it("send the command names and arguments the Rust side expects", async () => {
    await ipc.openRoot("/r");
    await ipc.listDir("/r/a");
    await ipc.readText("/r/a.txt");
    await ipc.writeText("/r/a.txt", "hi", null);
    await ipc.writeText("/r/a.txt", "hi", "tok");
    await ipc.gitStatus();
    await ipc.fileDiff("/r/a.txt");
    await ipc.loadState("sessions");
    await ipc.saveState("settings", { a: 1 });
    await ipc.setSelection({ path: "/r/a", start: 1, end: 2, text: "x" });
    await ipc.setSelection(null);
    await ipc.ptyWrite(3, "\n", { programs: ["pi"], data: "\r" });
    await ipc.ptyWrite(3, "ls\r");
    await ipc.ptyResize(3, 80, 24);
    await ipc.ptyKill(3);
    expect(calls).toEqual([
      ["open_root", { path: "/r" }],
      ["list_dir", { path: "/r/a" }],
      ["read_text", { path: "/r/a.txt" }],
      ["write_text", { path: "/r/a.txt", contents: "hi", expected: null }],
      ["write_text", { path: "/r/a.txt", contents: "hi", expected: "tok" }],
      ["git_status", {}],
      ["file_diff", { path: "/r/a.txt" }],
      ["load_state", { name: "sessions" }],
      ["save_state", { name: "settings", value: { a: 1 } }],
      ["set_selection", { selection: { path: "/r/a", start: 1, end: 2, text: "x" } }],
      ["set_selection", { selection: null }],
      ["pty_write", { id: 3, data: "\n", unless: { programs: ["pi"], data: "\r" } }],
      ["pty_write", { id: 3, data: "ls\r" }],
      ["pty_resize", { id: 3, cols: 80, rows: 24 }],
      ["pty_kill", { id: 3 }],
    ]);
  });

  it("spawns a pty and forwards channel output as bytes", async () => {
    const got: number[][] = [];
    const id = await ipc.ptySpawn(1, "00000000-0000-4000-8000-000000000001", "/r", 100, 30, (b) => got.push([...b]));
    expect(id).toBe(7);
    const [cmd, args] = calls[0];
    expect(cmd).toBe("pty_spawn");
    expect(args).toMatchObject({
      session: 1,
      tabId: "00000000-0000-4000-8000-000000000001",
      cwd: "/r",
      cols: 100,
      rows: 30,
    });
    const channel = args.onData as Channel<ArrayBuffer>;
    channel.onmessage(new Uint8Array([104, 105]).buffer);
    expect(got).toEqual([[104, 105]]);
  });

  it("builds pwfile:// URLs", () => {
    mockConvertFileSrc("macos");
    expect(ipc.fileUrl("/r/a b.png")).toBe("pwfile://localhost/%2Fr%2Fa%20b.png");
  });
});

describe("errors", () => {
  it("become IpcErrors with the backend's kind and message", async () => {
    mockIPC((cmd) => {
      if (cmd === "create_file") throw { kind: "exists", message: "File exists (os error 17)" };
      if (cmd === "read_text") throw { kind: "outside_root", message: "path outside opened folder" };
      if (cmd === "plugin:opener|open_url") throw "no browser";
      return null;
    });
    const e = await ipc.createFile("/r/a.txt").catch((e: unknown) => e);
    expect(e).toBeInstanceOf(IpcError);
    expect(errorKind(e)).toBe("exists");
    expect(String(e)).toBe("File exists (os error 17)");
    expect(`${e}`).toBe("File exists (os error 17)");
    await expect(ipc.readText("/etc/passwd")).rejects.toMatchObject({
      kind: "outside_root",
      message: "path outside opened folder",
    });
    const plugin = await ipc.openLink("https://example.com/").catch((e: unknown) => e);
    expect(errorKind(plugin)).toBe("other");
    expect(String(plugin)).toBe("no browser");
  });

  it("are dropped for acknowledgements", async () => {
    mockIPC(() => {
      throw { kind: "other", message: "gone" };
    });
    await expect(ipc.ptyAck(1, 10)).resolves.toBeUndefined();
  });
});

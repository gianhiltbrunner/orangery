// @vitest-environment happy-dom
import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { describe, expect, it, vi } from "vitest";
import { makeWorkspace } from "../../test/workspace-fixture";
import {
  agentHandlers,
  listenAll,
  onAgentEditFile,
  onAgentOpenFile,
  onAgentRequestAccess,
  onAgentStatus,
} from "./agent-events";

const shell = { name: "Shell", command: "", resume: "" };

describe("agent events", () => {
  it("routes status reports to the session", () => {
    const { ws, store } = makeWorkspace();
    const s = store.add(shell, "/r");
    onAgentStatus(store, { session: s.key, state: "busy", message: null }, 1000);
    expect(store.find(s.key)!.status).toBe("busy");
    onAgentStatus(store, { session: s.key, state: "idle", message: null }, 2000);
    expect(store.find(s.key)!.status).not.toBe("busy");
    store.setWindowFocused(false);
    onAgentStatus(store, { session: s.key, state: "attention", message: "Approve?" }, 3000);
    expect(store.find(s.key)!.message).toBe("Approve?");
    expect(ws.selected).toBeNull();
  });

  describe("open_file", () => {
    it("shows the file with its lines when the session is in the open folder", () => {
      const { ws, store, views } = makeWorkspace();
      ws.root = "/r";
      const s = store.add(shell, "/r");
      onAgentOpenFile(ws, { session: s.key, path: "/r/a.ts", line: 4, endLine: null, mode: "file" });
      expect(ws.selected).toBe("/r/a.ts");
      expect(ws.highlight).toEqual({ start: 4, end: 4 });
      expect(views.reveal).toHaveBeenCalledWith("/r/a.ts");
      onAgentOpenFile(ws, { session: s.key, path: "/r/b.ts", line: 2, endLine: 9, mode: "diff" });
      expect([ws.selected, ws.highlight, ws.mode]).toEqual(["/r/b.ts", { start: 2, end: 9 }, "diff"]);
    });

    it("doesn't yank the user to another folder: the tab asks for attention instead", () => {
      const { ws, store } = makeWorkspace();
      ws.root = "/r";
      store.setWindowFocused(false);
      const s = store.add(shell, "/other");
      onAgentOpenFile(ws, { session: s.key, path: "/other/a.ts", line: null, endLine: null, mode: "file" });
      expect(ws.selected).toBeNull();
      expect(store.find(s.key)!.message).toBe("Wants to show you a.ts");
    });

    it("ignores unknown sessions", () => {
      const { ws } = makeWorkspace();
      onAgentOpenFile(ws, { session: 99, path: "/r/a.ts", line: null, endLine: null, mode: "file" });
      expect(ws.selected).toBeNull();
    });
  });

  it("edit requests name the session", () => {
    const { ws, store } = makeWorkspace();
    ws.root = "/r";
    const s = store.add(shell, "/r");
    onAgentEditFile(ws, { session: s.key, path: "/r/MSG", id: 5 });
    expect(ws.agentEdit).toEqual({ id: 5, path: "/r/MSG", label: "Shell" });
    onAgentEditFile(ws, { session: 99, path: "/r/MSG2", id: 6 });
    expect(ws.agentEdit?.label).toBe("A session");
  });

  describe("request_access", () => {
    it("allows the host for the tab's sandbox once the user agrees", async () => {
      const { ws, store } = makeWorkspace();
      const s = store.add(shell, "/r");
      const deps = { ask: vi.fn(async (_m: string) => true), sandboxAllow: vi.fn(async () => "") };
      await onAgentRequestAccess(ws, { session: s.key, sandbox: "orangery-x", host: "pypi.org", reason: "pip" }, deps);
      expect(deps.ask.mock.calls[0][0]).toContain("Reason: pip");
      expect(deps.sandboxAllow).toHaveBeenCalledWith("sbx", "orangery-x", "pypi.org");
      expect(ws.toast).toBe("Allowed pypi.org for Shell");
    });

    it("keeps it blocked when denied, and ignores requests from outside a sandbox", async () => {
      const { ws, store } = makeWorkspace();
      const s = store.add(shell, "/r");
      const deps = { ask: vi.fn(async (_m: string) => false), sandboxAllow: vi.fn(async () => "") };
      await onAgentRequestAccess(ws, { session: s.key, sandbox: null, host: "x.org", reason: "" }, deps);
      expect(deps.ask).not.toHaveBeenCalled();
      await onAgentRequestAccess(ws, { session: s.key, sandbox: "orangery-x", host: "x.org", reason: "" }, deps);
      expect(deps.sandboxAllow).not.toHaveBeenCalled();
      expect(ws.toast).toBe("Kept x.org blocked");
    });

    it("says when sbx refused", async () => {
      const { ws } = makeWorkspace();
      const deps = {
        ask: vi.fn(async (_m: string) => true),
        sandboxAllow: vi.fn(async (): Promise<string> => Promise.reject("no sbx")),
      };
      await onAgentRequestAccess(ws, { session: 1, sandbox: "orangery-x", host: "x.org", reason: "" }, deps);
      expect(ws.toast).toBe("Couldn't allow x.org: no sbx");
    });
  });

  it("routes each agent event from Tauri, until stopped", async () => {
    mockIPC(() => {}, { shouldMockEvents: true });
    const { ws, store } = makeWorkspace();
    ws.root = "/r";
    const s = store.add(shell, "/r");
    const handlers = agentHandlers(ws);
    expect(Object.keys(handlers).sort()).toEqual([
      "agent-edit-file",
      "agent-open-file",
      "agent-request-access",
      "agent-status",
    ]);
    const stop = listenAll(handlers);
    await vi.waitFor(async () => {
      await emit("agent-open-file", { session: s.key, path: "/r/a.ts", line: null, endLine: null, mode: "file" });
      expect(ws.selected).toBe("/r/a.ts");
    });
    await emit("agent-status", { session: s.key, state: "busy", message: null });
    expect(store.find(s.key)!.status).toBe("busy");
    await emit("agent-edit-file", { session: s.key, path: "/r/b.ts", id: 1 });
    expect(ws.agentEdit?.path).toBe("/r/b.ts");
    // Not from a sandbox: nothing to ask.
    await emit("agent-request-access", { session: s.key, sandbox: null, host: "x.org", reason: "" });
    stop();
    await new Promise((r) => setTimeout(r, 0));
    await emit("agent-open-file", { session: s.key, path: "/r/c.ts", line: null, endLine: null, mode: "file" });
    expect(ws.selected).toBe("/r/b.ts");
    clearMocks();
  });
});

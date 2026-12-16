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
    /** The access prompt, answering with the button labelled `pick` (or Deny). */
    const answer = (pick: string) => vi.fn(async (_text: string, _o: { buttons?: unknown }) => pick);
    const allow = () => vi.fn(async () => "");
    const sandboxed = (store: ReturnType<typeof makeWorkspace>["store"], id?: string) =>
      store.add({ ...shell, ...(id && { id }), name: "Claude (sbx)" }, "/r");

    it("allows a host for this tab only, and shows it on the tab", async () => {
      const { ws, store, settings } = makeWorkspace();
      const s = sandboxed(store);
      const deps = { message: answer("Allow for this tab"), sandboxAllow: allow() };
      await onAgentRequestAccess(ws, { session: s.key, sandbox: "orangery-x", host: "pypi.org", reason: "pip" }, deps);
      expect(deps.message.mock.calls[0][0]).toContain("Reason: pip");
      // A tab without a known profile can't add it to one.
      expect(deps.message.mock.calls[0][1].buttons).toEqual({ ok: "Allow for this tab", cancel: "Deny" });
      expect(deps.sandboxAllow).toHaveBeenCalledWith("sbx", "orangery-x", "pypi.org");
      expect(s.allowedHosts).toEqual(["pypi.org"]);
      expect(store.serialize().sessions[0].allowedHosts).toEqual(["pypi.org"]);
      expect(settings.profiles.some((p) => p.sandboxAllow.includes("pypi.org"))).toBe(false);
      expect(ws.toast).toBe("Allowed pypi.org for Claude (sbx)");
    });

    it("adds a host to the tab's profile, so its new tabs get it too", async () => {
      mockIPC(() => undefined);
      const { ws, store, settings } = makeWorkspace();
      settings.profile("claude")!.sandboxDeny = ["registry.opentofu.org"];
      const s = sandboxed(store, "claude");
      const deps = { message: answer("Always for Claude"), sandboxAllow: allow() };
      await onAgentRequestAccess(
        ws,
        { session: s.key, sandbox: "orangery-x", host: "registry.opentofu.org", reason: "" },
        deps,
      );
      expect(deps.message.mock.calls[0][1].buttons).toEqual({
        yes: "Allow for this tab",
        no: "Always for Claude",
        cancel: "Deny",
      });
      expect(deps.sandboxAllow).toHaveBeenCalledWith("sbx", "orangery-x", "registry.opentofu.org");
      expect(settings.profile("claude")).toMatchObject({ sandboxAllow: ["registry.opentofu.org"], sandboxDeny: [] });
      expect(s.allowedHosts).toEqual([]);
      expect(ws.toast).toBe("Allowed registry.opentofu.org for Claude");
      clearMocks();
    });

    it("falls back to this tab when the profile went while the prompt was open", async () => {
      const { ws, store, settings } = makeWorkspace();
      const s = sandboxed(store, "claude");
      const message = vi.fn(async () => {
        settings.profiles = settings.profiles.filter((p) => p.id !== "claude");
        return "Always for Claude";
      });
      await onAgentRequestAccess(
        ws,
        { session: s.key, sandbox: "orangery-x", host: "a.org", reason: "" },
        {
          message,
          sandboxAllow: allow(),
        },
      );
      expect(s.allowedHosts).toEqual(["a.org"]);
      expect(ws.toast).toBe("Allowed a.org for Claude (sbx)");
    });

    it("keeps it blocked when denied, and ignores requests from outside a sandbox", async () => {
      const { ws, store } = makeWorkspace();
      const s = sandboxed(store, "claude");
      const deps = { message: answer("Deny"), sandboxAllow: allow() };
      await onAgentRequestAccess(ws, { session: s.key, sandbox: null, host: "x.org", reason: "" }, deps);
      expect(deps.message).not.toHaveBeenCalled();
      await onAgentRequestAccess(ws, { session: s.key, sandbox: "orangery-x", host: "x.org", reason: "" }, deps);
      expect(deps.sandboxAllow).not.toHaveBeenCalled();
      expect(s.allowedHosts).toEqual([]);
      expect(ws.toast).toBe("Kept x.org blocked");
    });

    it("says when sbx refused, and remembers nothing", async () => {
      const { ws, store } = makeWorkspace();
      const s = sandboxed(store);
      const deps = {
        message: answer("Allow for this tab"),
        sandboxAllow: vi.fn(async (): Promise<string> => Promise.reject("no sbx")),
      };
      await onAgentRequestAccess(ws, { session: s.key, sandbox: "orangery-x", host: "x.org", reason: "" }, deps);
      expect(ws.toast).toBe("Couldn't allow x.org: no sbx");
      expect(s.allowedHosts).toEqual([]);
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

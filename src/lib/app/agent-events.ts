/**
 * What agents ask of the window (through Orangery's MCP server and the
 * `orangery` command): report their status, show a file, edit a file, reach
 * a blocked host from their sandbox.
 */
import { listen } from "@tauri-apps/api/event";
import { ask } from "@tauri-apps/plugin-dialog";
import { sandboxAllow } from "../ipc";
import { basename } from "../paths";
import { DEFAULT_PROVIDER } from "../sandbox-providers";
import { sessionLabel, type SessionStore } from "../session-store.svelte";
import type { Workspace } from "./workspace.svelte";

export interface AgentStatus {
  session: number;
  state: string;
  message: string | null;
}
export interface AgentOpenFile {
  session: number;
  path: string;
  line: number | null;
  endLine: number | null;
  mode: "file" | "diff";
}
export interface AgentEditFile {
  session: number;
  path: string;
  id: number;
}
export interface AgentRequestAccess {
  session: number;
  sandbox: string | null;
  host: string;
  reason: string;
}

/** POST /status: busy, idle, or a message that needs the user. */
export function onAgentStatus(store: SessionStore, p: AgentStatus, now = performance.now()) {
  if (p.state === "busy") store.progress(p.session, true, now);
  else if (p.state === "idle") store.progress(p.session, false, now);
  else store.notify(p.session, p.message ?? "", now);
}

/** open_file: shows the file, unless the session is in another folder than the one open. */
export function onAgentOpenFile(ws: Workspace, p: AgentOpenFile, now = performance.now()) {
  const s = ws.store.find(p.session);
  if (!s) return;
  // Don't yank the user to another folder; tell them instead.
  if (s.folder !== ws.root) {
    ws.store.notify(p.session, `Wants to show you ${basename(p.path)}`, now);
    return;
  }
  ws.openFile(p.path, p.line ? { start: p.line, end: p.endLine ?? p.line } : null, p.mode);
}

/** `orangery edit`: opens the file in the editor; the program waits until it's done. */
export function onAgentEditFile(ws: Workspace, p: AgentEditFile) {
  const s = ws.store.find(p.session);
  ws.beginAgentEdit(p.id, p.path, s ? sessionLabel(s) : "A session");
}

/** request_access from a sandboxed agent: the user decides, for that tab's sandbox only. */
export async function onAgentRequestAccess(ws: Workspace, p: AgentRequestAccess, deps = { ask, sandboxAllow }) {
  if (!p.sandbox) return;
  const s = ws.store.find(p.session);
  const who = s ? sessionLabel(s) : "An agent";
  ws.store.notify(p.session, `Asks to reach ${p.host}`, performance.now());
  const why = p.reason ? `\n\nReason: ${p.reason}` : "";
  const allow = await deps.ask(
    `${who} asks to reach ${p.host} from its sandbox.${why}\n\nAllow it for this tab's sandbox only?`,
    {
      title: "Network access",
      kind: "warning",
      okLabel: "Allow",
      cancelLabel: "Deny",
    },
  );
  if (!allow) return ws.flash(`Kept ${p.host} blocked`);
  await deps.sandboxAllow(s?.profile.sandbox?.provider ?? DEFAULT_PROVIDER, p.sandbox, p.host).then(
    () => ws.flash(`Allowed ${p.host} for ${who}`),
    (e) => ws.flash(`Couldn't allow ${p.host}: ${e}`, 6000),
  );
}

/** Listens to Tauri events by name; returns one function that stops them all. */
export function listenAll(handlers: Record<string, (payload: never) => void>) {
  const stops = Object.entries(handlers).map(([name, fn]) => listen(name, (e) => fn(e.payload as never)));
  return () => {
    for (const s of stops) s.then((f) => f()).catch(() => {});
  };
}

/** The agent events, routed to the workspace. */
export function agentHandlers(ws: Workspace) {
  return {
    "agent-status": (p: AgentStatus) => onAgentStatus(ws.store, p),
    "agent-open-file": (p: AgentOpenFile) => onAgentOpenFile(ws, p),
    "agent-edit-file": (p: AgentEditFile) => onAgentEditFile(ws, p),
    "agent-request-access": (p: AgentRequestAccess) => void onAgentRequestAccess(ws, p),
  };
}

// Orangery integration for pi (which has no MCP support): two tools that call
// Orangery's MCP endpoint, working/idle status for the session's tab, and a
// session name from the first prompt (pi only names sessions on `/name`, and
// its terminal title, which names the tab, shows that name).
// Orangery writes this file and starts pi with `-e` pointing at it.
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { Type } from "typebox";

const url = process.env.ORANGERY_MCP_URL;
const token = process.env.ORANGERY_MCP_TOKEN;

function post(path: string, body: unknown) {
  return fetch(url!.replace(/\/mcp$/, path), {
    method: "POST",
    headers: { "content-type": "application/json", authorization: `Bearer ${token}` },
    body: JSON.stringify(body),
  });
}

async function callTool(name: string, args: Record<string, unknown>) {
  try {
    const res = await post("/mcp", { jsonrpc: "2.0", id: 1, method: "tools/call", params: { name, arguments: args } });
    const reply = await res.json();
    return reply.result ?? { content: [{ type: "text", text: reply.error?.message ?? "Orangery error" }], isError: true };
  } catch {
    return { content: [{ type: "text", text: "Orangery is not reachable." }], isError: true };
  }
}

const status = (state: "busy" | "idle") => post("/status", { state }).catch(() => {});

/** Longest automatic session name. */
const MAX_NAME = 40;

/**
 * A short session name from a prompt: its first line, whitespace collapsed,
 * cut at a word boundary. Null for slash commands and empty prompts.
 */
export function nameFromPrompt(text: string): string | null {
  const line = text.trim().split("\n")[0].replace(/\s+/g, " ").trim();
  if (!line || line.startsWith("/")) return null;
  if (line.length <= MAX_NAME) return line;
  const cut = line.slice(0, MAX_NAME);
  const space = cut.lastIndexOf(" ");
  return `${(space > MAX_NAME / 2 ? cut.slice(0, space) : cut).replace(/[\s,.;:!?-]+$/, "")}…`;
}

export default function (pi: ExtensionAPI) {
  // Naming works with or without Orangery's server. Older pi versions lack
  // session names: then nothing happens.
  pi.on("input", async (event) => {
    if (event.source === "interactive" && pi.setSessionName && !pi.getSessionName?.()) {
      const name = nameFromPrompt(event.text);
      if (name) pi.setSessionName(name);
    }
    return { action: "continue" };
  });

  if (!url || !token) return;

  pi.registerTool({
    name: "orangery_get_selection",
    label: "Orangery selection",
    description: "Get the text the user selected in Orangery's file preview, with its path and lines.",
    parameters: Type.Object({}),
    async execute() {
      const r = await callTool("get_selection", {});
      return { content: r.content, details: {} };
    },
  });

  pi.registerTool({
    name: "orangery_open_file",
    label: "Show in Orangery",
    description: "Show a file to the user in Orangery's preview, optionally highlighting lines.",
    parameters: Type.Object({
      path: Type.String(),
      line: Type.Optional(Type.Integer({ minimum: 1 })),
      end_line: Type.Optional(Type.Integer({ minimum: 1 })),
    }),
    async execute(_id, params) {
      const r = await callTool("open_file", params);
      return { content: r.content, details: {} };
    },
  });

  pi.on("agent_start", async () => void status("busy"));
  pi.on("agent_settled", async () => void status("idle"));
}

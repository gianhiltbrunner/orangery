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

/** Openers that say nothing about the task ("Hey, can you please …"). */
const FILLER = /^(?:(?:hey|hi|hello|ok|okay|so|please|pls|now)\b[\s,!.]*|(?:can|could|would|will) you\b\s*|i(?:'d| would) like (?:you )?to\b\s*|i want (?:you )?to\b\s*|help me\b\s*|let'?s\b\s*)+/i;

/** `text` cut at a word boundary to `max` characters ("…" if it was longer). */
function clip(text: string, max = MAX_NAME) {
  if (text.length <= max) return text;
  const cut = text.slice(0, max);
  const space = cut.lastIndexOf(" ");
  return `${(space > max / 2 ? cut.slice(0, space) : cut).replace(/[\s,.;:!?-]+$/, "")}…`;
}

/**
 * A short session name from a prompt, used until a generated title arrives:
 * its first line without filler openers, whitespace collapsed, cut at a word
 * boundary. Null for slash commands and empty prompts.
 */
export function nameFromPrompt(text: string): string | null {
  const first = text.trim().split("\n")[0].replace(/\s+/g, " ").trim();
  if (!first || first.startsWith("/")) return null;
  const line = first.replace(FILLER, "").replace(/^[\s,.;:!?-]+/, "") || first;
  return clip(line.charAt(0).toUpperCase() + line.slice(1));
}

/** What the model is asked for; its answer goes through `parseTitle`. */
export const TITLE_PROMPT =
  "You name coding sessions. Reply with only a title of 3 to 6 words that says what the session is about, " +
  "like \"Fix login redirect bug\" or \"Add CSV export to reports\". No quotes, no punctuation at the end.";

/** The model's reply as a session name: its first line, without quotes, markdown or a "Title:" label. */
export function parseTitle(reply: string): string | null {
  const line = reply
    .trim()
    .split("\n")[0]
    .replace(/^(?:title|name)\s*:\s*/i, "")
    .replace(/[*_`#]/g, "")
    .replace(/^["'“”‘’]+|["'“”‘’]+$/g, "")
    .replace(/[\s.!?,;:]+$/, "")
    .replace(/\s+/g, " ")
    .trim();
  return line ? clip(line) : null;
}

type TextPart = { type: string; text?: string };
const textOf = (content: unknown) =>
  typeof content === "string"
    ? content
    : Array.isArray(content)
      ? (content as TextPart[])
          .filter((c) => c?.type === "text" && typeof c.text === "string")
          .map((c) => c.text)
          .join("\n")
      : "";

/** How much of the prompt and the first answer the title request sees. */
const TITLE_INPUT_CHARS = 1500;
const TITLE_TIMEOUT_MS = 30_000;

/**
 * Runs one part of the integration. pi's extension API changes between
 * versions: a part that no longer fits is skipped (logged), so pi still
 * starts and the other parts keep working.
 */
function part(name: string, run: () => void) {
  try {
    run();
  } catch (e) {
    console.error(`Orangery: skipped ${name} (${e instanceof Error ? e.message : e})`);
  }
}

export default function (pi: ExtensionAPI) {
  part("session names", () => naming(pi));
  if (!url || !token) return;
  part("tools", () => tools(pi));
  part("status", () => {
    pi.on("agent_start", async () => void status("busy"));
    pi.on("agent_settled", async () => void status("idle"));
  });
}

function naming(pi: ExtensionAPI) {
  // Naming works with or without Orangery's server. Older pi versions lack
  // session names: then nothing happens. A name the user gives (`/name`) is
  // never replaced: only one this extension set itself. Every handler
  // swallows its own errors: a changed event or API means no name, nothing more.
  let firstPrompt: string | null = null;
  let ours: string | null = null;
  let titled = false;

  pi.on("input", async (event) => {
    try {
      if (event.source !== "interactive" || typeof event.text !== "string") return { action: "continue" };
      if (!pi.setSessionName || pi.getSessionName?.()) return { action: "continue" };
      const name = nameFromPrompt(event.text);
      if (name) {
        pi.setSessionName(name);
        ours = name;
        firstPrompt = event.text;
      }
    } catch {
      // No name; the prompt goes through unchanged.
    }
    return { action: "continue" };
  });

  // After the first answer: one small request to the session's own model for
  // a real title. Runs in the background; any failure keeps the prompt's name.
  pi.on("agent_end", async (event, ctx) => {
    try {
      if (titled || !firstPrompt || !ours) return;
      titled = true;
      const model = ctx?.model;
      const registry = ctx?.modelRegistry;
      if (!model || typeof registry?.complete !== "function" || registry.hasConfiguredAuth?.(model) === false) return;
      const answer = [...(Array.isArray(event?.messages) ? event.messages : [])]
        .reverse()
        .find((m) => m?.role === "assistant");
      const input =
        `First message:\n${firstPrompt.slice(0, TITLE_INPUT_CHARS)}` +
        (answer ? `\n\nStart of the answer:\n${textOf(answer.content).slice(0, TITLE_INPUT_CHARS)}` : "");
      const named = ours;
      void registry
        .complete(
          model,
          {
            systemPrompt: TITLE_PROMPT,
            messages: [{ role: "user", content: [{ type: "text", text: input }], timestamp: Date.now() }],
          },
          { signal: AbortSignal.timeout(TITLE_TIMEOUT_MS) },
        )
        .then((reply) => {
          const title = reply?.stopReason === "error" ? null : parseTitle(textOf(reply?.content));
          // Only if the name is still ours: the user may have used /name meanwhile.
          if (title && pi.getSessionName?.() === named) {
            pi.setSessionName(title);
            ours = title;
          }
        })
        .catch(() => {});
    } catch {
      // No generated title; the prompt's name stays.
    }
  });
}

function tools(pi: ExtensionAPI) {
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
}

// Everything vendor-specific about the agents Orangery knows, behind one
// adapter per agent: how a profile is recognised, and how its launch commands
// get MCP flags, a per-tab conversation and hook settings. The rest of the
// frontend calls the generic functions here and never names an agent.
// src-tauri/src/agents.rs is the Rust side of the same table.

const isWindows = typeof navigator !== "undefined" && navigator.userAgent.includes("Windows");

/** `$NAME` / `"$NAME"` for POSIX shells and fish; `$env:NAME` for PowerShell. */
const v = (name: string) => (isWindows ? `$env:${name}` : `$${name}`);
const q = (name: string) => `"${v(name)}"`;

/** The agents with an adapter (as `AGENTS` in src-tauri/src/agents.rs). */
export const AGENT_KINDS = ["claude", "codex", "opencode", "pi"] as const;
export type AgentKind = (typeof AGENT_KINDS)[number];
/** A profile's optional `agent` field: an adapter, or `none` for no agent at all. */
export type AgentField = AgentKind | "none";

export const isAgentKind = (k: unknown): k is AgentKind => AGENT_KINDS.includes(k as AgentKind);
export const validAgentField = (f: unknown): f is AgentField => f === "none" || isAgentKind(f);

const ASSIGNMENT = /^[A-Za-z_][A-Za-z0-9_]*=/;

/** The first word of a command that isn't a `NAME=value` assignment, as written. */
function programWord(command: string) {
  return (
    command
      .trim()
      .split(/\s+/)
      .find((w) => w && !ASSIGNMENT.test(w)) ?? null
  );
}

/**
 * The program a shell command starts: the base name of its first word, after
 * any `NAME=value` assignments (`FOO=1 /usr/bin/claude -c` → `claude`),
 * without a Windows extension. As `agents::program` in Rust.
 */
export function programName(command: string): string | null {
  const word = programWord(command)?.replace(/^["']+|["']+$/g, "");
  if (!word) return null;
  const base = word
    .split(/[/\\]/)
    .pop()!
    .replace(/\.(exe|cmd|ps1)$/i, "");
  return base || null;
}

/**
 * The agent a profile runs: its explicit `agent` field if it has one (`none`:
 * no agent), else the program its command starts. Nothing for anything else
 * (plain shells, other tools).
 */
export function detectAgent(p: { command: string; agent?: string | null }): AgentKind | null {
  if (p.agent) return isAgentKind(p.agent) ? p.agent : null;
  const name = programName(p.command);
  return isAgentKind(name) ? name : null;
}

const escape = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

/**
 * Where `program` runs as a command in a shell line: at the start or after
 * `;`, `&&`, `||`, `|`, `{` or `(`, optionally after `VAR=value` prefixes.
 */
const invocation = (program: string) =>
  new RegExp(`(^|[;&|{(])(\\s*(?:[A-Za-z_][A-Za-z0-9_]*=\\S*\\s+)*)${escape(program)}(?=\\s|$|[;&|)}])`, "g");

/**
 * Each run of `program` in `command`, with the arguments that follow it up to
 * the next `;`, `&&`, `||`, `|` or bracket, replaced by `f(args)`.
 */
function eachRun(program: string, command: string, f: (args: string) => string) {
  const runs = new RegExp(`${invocation(program).source}([^;&|)}]*)`, "g");
  return command.replace(runs, (_, at: string, pre: string, args: string) => `${at}${pre}${program}${f(args)}`);
}

/**
 * How `kind` is invoked in `command`: its first program word when that is the
 * agent (`/opt/bin/claude`), else the agent's own name (`cd x && claude`).
 * `wrapper`: the profile says its program is the agent (its `agent` field),
 * so a first word that isn't (`my-claude`) is used when the name isn't there.
 */
export function programFor(kind: AgentKind, command: string, wrapper = false) {
  const word = programWord(command);
  if (word && programName(word) === kind) return word;
  if (!wrapper || new RegExp(invocation(kind).source).test(command)) return kind;
  return word ?? kind;
}

/** How a command names its program, for an adapter (see `programFor`). */
type Program = (command: string) => string;

/**
 * Resume if there is something to resume, otherwise start fresh: e.g.
 * `claude --continue` fails in a folder with no earlier conversation.
 */
export const orElse = (resume: string, fresh: string) =>
  isWindows ? `${resume}; if (-not $?) { ${fresh} }` : `${resume} || ${fresh}`;

/** Alt+Enter, as a terminal sends it. */
const ALT_ENTER = "\x1b\r";

interface Adapter {
  /**
   * What Shift+Enter sends for a new line in its prompt: terminals have no
   * byte of their own for it, and the agents differ (Alt+Enter sends in pi).
   */
  newline: string;
  /**
   * `program` with the flags that connect it to Orangery's MCP server,
   * through variables Orangery sets in every session (see agents.rs).
   */
  mcp: (program: string) => string;
  /** The name sandbox providers run it by (`sbx run <name>`), if they can. */
  sandbox?: string;
  /** A resume argument in a tab's own sandbox, where "continue" means its conversation. */
  sandboxResumeArg?: (arg: string) => string;
  /** Host launch commands with the agent's per-tab conversation (see `launch`). */
  perTab?: (command: string, resume: string, program: Program) => { command: string; resume: string };
  /** What tabs saved before tab ids run instead (see `upgradeSnapshot`). */
  legacy?: { command: string; resume: string };
  /** It has a subscription login Orangery can store for its sandboxes (`agent_login_*`). */
  sandboxLogin?: boolean;
}

// Claude tabs each keep their own conversation: Orangery starts it under the
// tab's id and resumes the one Claude last reported, so profiles show plain
// `claude` and `claude --resume`.
const TAB = q("ORANGERY_TAB_ID");
/** The conversation to resume: the one Claude last reported for the tab (its SessionStart hook), else the tab's id. */
const CLAUDE_SESSION = q("ORANGERY_CLAUDE_SESSION");
/** Claude settings with that hook (written by the app, set in every session). */
const CLAUDE_SETTINGS = q("ORANGERY_CLAUDE_SETTINGS");
const PICKS_CONVERSATION = /(^|\s)(--resume|-r|--continue|-c|--session-id|--fork-session)(?=\s|=|$)/;

/** `claude …` → `claude --session-id <tab> …`, unless it already picks a conversation. */
const withTabSession = (command: string, program: Program) =>
  eachRun(program(command), command, (args) => (PICKS_CONVERSATION.test(args) ? args : ` --session-id ${TAB}${args}`));

/** `claude --resume` without an id → `claude --resume <the tab's conversation>`. */
const withTabResume = (command: string, program: Program) =>
  eachRun(program(command), command, (args) =>
    args.replace(/(^|\s)(--resume|-r)(?=\s+-|\s*$)/, `$1$2 ${CLAUDE_SESSION}`),
  );

/** `claude …` → `claude --settings <Orangery's hook> …`, unless it has its own `--settings`. */
const withHook = (command: string, program: Program) =>
  eachRun(program(command), command, (args) =>
    /(^|\s)--settings(\s|=)/.test(args) ? args : ` --settings ${CLAUDE_SETTINGS}${args}`,
  );

/** Whether a resume command reopens the tab's own conversation (not counting its fallback). */
export const resumesTab = (resume: string) => /^[^|;]*ORANGERY_(TAB_ID|CLAUDE_SESSION)/.test(resume);

export const ADAPTERS: Record<AgentKind, Adapter> = {
  claude: {
    newline: ALT_ENTER,
    mcp: (p) => `${p} --mcp-config ${q("ORANGERY_MCP_CONFIG")}`,
    sandbox: "claude",
    // Claude's bare --resume opens a picker; in a tab's own sandbox, --continue is its conversation.
    sandboxResumeArg: (w) => (w === "--resume" ? "--continue" : w),
    perTab: (command, resume, p) => {
      const run = withHook(withTabSession(command, p), p);
      // A fresh start in the resume command (the user's own fallback) also gets the id.
      let again = withHook(withTabSession(withTabResume(resume, p), p), p);
      if (again && resumesTab(again) && !/\|\||; if \(/.test(again)) again = orElse(again, run);
      return { command: run, resume: again };
    },
    legacy: { command: "claude", resume: orElse("claude --continue", "claude") },
    sandboxLogin: true,
  },
  // Codex parses `-c` values as TOML and falls back to a plain string, so no quoting needed.
  codex: {
    newline: ALT_ENTER,
    mcp: (p) =>
      `${p} -c mcp_servers.orangery.url=${v("ORANGERY_MCP_URL")} -c mcp_servers.orangery.bearer_token_env_var=ORANGERY_MCP_TOKEN`,
    sandbox: "codex",
  },
  opencode: {
    newline: ALT_ENTER,
    mcp: (p) =>
      isWindows
        ? `$env:OPENCODE_CONFIG_CONTENT=${v("ORANGERY_OPENCODE_CONFIG")}; ${p}`
        : `OPENCODE_CONFIG_CONTENT=${q("ORANGERY_OPENCODE_CONFIG")} ${p}`,
    sandbox: "opencode",
  },
  pi: { newline: "\n", mcp: (p) => `${p} -e ${q("ORANGERY_PI_EXTENSION")}` },
};

/** Agents sandbox providers can run, by their sandbox names. */
export const SANDBOX_AGENTS = AGENT_KINDS.flatMap((k) => ADAPTERS[k].sandbox ?? []);

/** The agent a sandbox name stands for. */
export const agentOfSandbox = (name: string) => AGENT_KINDS.find((k) => ADAPTERS[k].sandbox === name) ?? null;

/** The agent whose sandbox login the settings offer (only one has one so far). */
export const LOGIN_AGENT: AgentKind | null = AGENT_KINDS.find((k) => ADAPTERS[k].sandboxLogin) ?? null;

/**
 * What Shift+Enter sends in a tab (its snapshot) while one of `programs` runs
 * there, or null where it stays a plain Enter: shells and other programs give
 * these bytes other meanings.
 */
export function newlineFor(tab: {
  command: string;
  agent?: AgentField;
  plain?: { command: string };
  sandbox?: { agent: string };
}): { data: string; programs: string[] } | null {
  const command = tab.plain?.command ?? tab.command;
  const kind = tab.sandbox
    ? agentOfSandbox(tab.sandbox.agent)
    : (detectAgent({ command, agent: tab.agent }) ??
      // Restored tabs may say it only in their launch command (MCP setup).
      (tab.agent ? null : (AGENT_KINDS.find((k) => stripMcp(k, tab.command).found) ?? null)));
  if (!kind) return null;
  return { data: ADAPTERS[kind].newline, programs: [...new Set([kind, programName(command) ?? kind])] };
}

/** `command` with the agent's MCP flags added to each run of it. */
export function withMcp(kind: AgentKind | null, command: string, wrapper = false) {
  if (!kind || !command) return command;
  const program = programFor(kind, command, wrapper);
  const flags = ADAPTERS[kind].mcp(program);
  return command.replace(invocation(program), (_, at: string, pre: string) => `${at}${pre}${flags}`);
}

/**
 * `command` without the MCP flags earlier versions stored in profiles. They
 * weren't always right after the program (`pi --continue -e "…"`), so the
 * text added before and after it is removed wherever it appears.
 */
export function stripMcp(kind: string, command: string) {
  if (!isAgentKind(kind)) return { command, found: false };
  const full = ADAPTERS[kind].mcp(kind);
  const at = full.indexOf(kind);
  const [before, after] = [full.slice(0, at), full.slice(at + kind.length)];
  let stripped = command;
  for (const part of [before, after]) if (part) stripped = stripped.split(part).join("");
  return { command: stripped, found: stripped !== command };
}

/**
 * What a tab runs for a profile's commands, given the agent it runs: the
 * agent's per-tab conversation (if it has one), and MCP flags if `mcp`.
 * `wrapper`: see `programFor`.
 */
export function launch(kind: AgentKind | null, command: string, resume: string, mcp: boolean, wrapper = false) {
  const perTab = kind && ADAPTERS[kind].perTab;
  const run = perTab ? perTab(command, resume, (c) => programFor(kind, c, wrapper)) : { command, resume };
  const flags = (c: string) => (mcp ? withMcp(kind, c, wrapper) : c);
  return { command: flags(run.command), resume: flags(run.resume) };
}

/**
 * Earlier built-in command/resume pairs (without MCP flags), by agent,
 * upgraded in place to the current ones when the user never changed them.
 */
export const PREVIOUS_DEFAULTS: Record<AgentKind, { command: string[]; resume: string[] }> = {
  claude: {
    command: ["claude", `claude --session-id ${TAB}`, `claude --settings ${CLAUDE_SETTINGS} --session-id ${TAB}`],
    resume: [
      "",
      "claude --continue",
      ADAPTERS.claude.legacy!.resume,
      orElse(`claude --resume ${TAB}`, `claude --session-id ${TAB}`),
      orElse(
        `claude --settings ${CLAUDE_SETTINGS} --resume ${CLAUDE_SESSION}`,
        `claude --settings ${CLAUDE_SETTINGS} --session-id ${TAB}`,
      ),
    ],
  },
  codex: { command: ["codex"], resume: ["codex resume --last"] },
  opencode: { command: ["opencode"], resume: ["opencode --continue"] },
  pi: { command: ["pi"], resume: ["pi --continue"] },
};

/**
 * Where an agent refused an option Orangery added to its launch command
 * ("error: unknown option '--session-id'", "unexpected argument '-c' found",
 * "Unknown option: -e"): that option, else null. Only options in `integrated`
 * but not in the profile's own `plain` command count, so a typo of the user's
 * own never blames Orangery. `output` is what the terminal showed early on.
 */
export function rejectedFlag(output: string, integrated: string, plain: string): string | null {
  // eslint-disable-next-line no-control-regex -- terminal escapes, removed before matching
  const text = output.replace(/\x1b\[[0-9;?]*[A-Za-z]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)/g, "");
  const words = (c: string) => new Set(c.split(/[\s=]+/));
  const ours = words(integrated);
  const theirs = words(plain);
  const refused =
    /(?:unknown|unexpected|unrecognized|invalid)\s+(?:option|argument|flag)s?\s*:?\s*['"`]?(-{1,2}[A-Za-z][\w-]*)/gi;
  for (const m of text.matchAll(refused)) {
    if (ours.has(m[1]) && !theirs.has(m[1])) return m[1];
  }
  return null;
}

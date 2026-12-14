import { invoke } from "@tauri-apps/api/core";
import { THEME_IDS } from "./themes";

/** A kind of session the user can open: a command typed into a login shell. */
export interface Profile {
  id: string;
  name: string;
  /** Empty means a plain shell. */
  command: string;
  /** Used instead of `command` when a tab is restored after a restart; empty = command. */
  resume: string;
  /** Only enabled profiles appear in the + menu. All start disabled. */
  enabled: boolean;
  /**
   * Known agents (see `MCP_AGENTS`): connect to Orangery's MCP server, by
   * adding its flags when the session starts. Ignored for other profiles.
   */
  mcp: boolean;
  /** Where it runs: on this machine, or in a Docker Sandbox (`sbx`, installed separately). */
  sandbox: Sandbox;
  /** In a sandbox: hosts this agent may also reach, on top of sbx's global policy. */
  sandboxAllow: string[];
  /** In a sandbox: hosts this agent may not reach. */
  sandboxDeny: string[];
  /**
   * In a sandbox: AWS through Orangery, signed on this computer with this
   * host profile's credentials (empty: no AWS). The secret never enters it.
   */
  awsProfile: string;
  /** Its default region. */
  awsRegion: string;
  /** In a sandbox: more host folders, at the same path (read-only unless `write`). */
  sandboxMounts: Mount[];
}

/** A host folder a sandbox also gets. */
export interface Mount {
  path: string;
  write: boolean;
}

/**
 * A folder path a sandbox can get: absolute, without the `:` or `,` sbx uses
 * as separators (a Windows drive letter's colon is fine). The app checks the
 * rest (exists, not the whole disk or home folder) when it creates the sandbox.
 */
export const validMountPath = (p: string) =>
  (p.startsWith("/") || /^[A-Za-z]:[\\/]/.test(p)) && !/[,]/.test(p) && !p.slice(2).includes(":") && p.length > 1;

const mountList = (v: unknown): Mount[] =>
  Array.isArray(v)
    ? v
        .filter((m): m is Mount => !!m && typeof m === "object" && typeof m.path === "string" && validMountPath(m.path))
        .map((m) => ({ path: m.path, write: m.write === true }))
    : [];

/** An AWS profile name Orangery passes to the aws CLI (same check as Rust). */
export const validAwsProfile = (p: string) => /^[A-Za-z0-9_.@+][A-Za-z0-9_.@+-]{0,127}$/.test(p);
/** An AWS region (`eu-central-2`). */
export const validAwsRegion = (r: string) => /^[a-z0-9-]{1,32}$/.test(r);

/**
 * A host for a sandbox network rule: a domain (`*.` wildcard allowed), an
 * IPv4 address or `[v6]`, optionally `:port`. Same check as Rust's
 * `sandbox::valid_host`, so nothing else reaches `sbx`.
 */
export function validHost(host: string) {
  const port = (p: string) => /^\d{1,5}$/.test(p);
  if (host.startsWith("[")) {
    const m = /^\[([0-9a-fA-F:]+)\](?::(.*))?$/.exec(host);
    return !!m && m[1].includes(":") && (m[2] === undefined || port(m[2]));
  }
  const [name0, p, extra] = host.split(":");
  if (extra !== undefined || (p !== undefined && !port(p))) return false;
  const name = name0.startsWith("*.") ? name0.slice(2) : name0;
  return (
    name.length > 0 &&
    name.length <= 253 &&
    /^[A-Za-z0-9.-]+$/.test(name) &&
    !/^[-.]|[-.]$|\.\./.test(name)
  );
}

/** Valid, distinct hosts from a saved list. */
const hostList = (v: unknown) =>
  Array.isArray(v) ? [...new Set(v.filter((h): h is string => typeof h === "string" && validHost(h)))] : [];

export type Sandbox = "host" | "sbx";

/** "system" or a theme id from themes.ts. */
export type Theme = string;
export type UiFont = "geist" | "system" | "mono";

export interface SettingsData {
  profiles: Profile[];
  /** Profile opened when the app starts; null opens nothing. */
  startup: string | null;
  reopenLastFolder: boolean;
  theme: Theme;
  uiFont: UiFont;
  terminalFontSize: number;
  /** Interface text size in percent; the terminal has its own size. */
  uiScale: number;
  /** Vim keys in the editor and the preview. */
  editorVim: boolean;
  /** Agents (not plain shells) may only run in a sandbox: never on the host. */
  requireSandbox: boolean;
  /** Run Orangery's MCP server for agents (off: not started at all; needs a restart). */
  mcpServer: boolean;
  /** Notify when a session you can't see needs you. */
  notifications: boolean;
  /** Built-in profile ids already offered, so removed ones aren't re-added. */
  builtins: string[];
}

export const newId = () => Math.random().toString(36).slice(2, 10);

export const FONT_SIZE = { min: 9, max: 24 };
export const UI_SCALE = { min: 80, max: 150 };

const isWindows = typeof navigator !== "undefined" && navigator.userAgent.includes("Windows");

/** `$NAME` / `"$NAME"` for POSIX shells and fish; `$env:NAME` for PowerShell. */
const v = (name: string) => (isWindows ? `$env:${name}` : `$${name}`);
const q = (name: string) => `"${v(name)}"`;

// Each known agent connects to Orangery's MCP server through variables that
// Orangery sets in every session (see src-tauri/src/agents.rs). The flags are
// added when a session starts (`withMcp`), so profiles show the plain command.
// Codex parses `-c` values as TOML and falls back to a plain string, so no
// quoting needed.
const MCP_FLAGS: Record<string, (program: string) => string> = {
  claude: (p) => `${p} --mcp-config ${q("ORANGERY_MCP_CONFIG")}`,
  codex: (p) =>
    `${p} -c mcp_servers.orangery.url=${v("ORANGERY_MCP_URL")} -c mcp_servers.orangery.bearer_token_env_var=ORANGERY_MCP_TOKEN`,
  opencode: (p) =>
    isWindows
      ? `$env:OPENCODE_CONFIG_CONTENT=${v("ORANGERY_OPENCODE_CONFIG")}; ${p}`
      : `OPENCODE_CONFIG_CONTENT=${q("ORANGERY_OPENCODE_CONFIG")} ${p}`,
  pi: (p) => `${p} -e ${q("ORANGERY_PI_EXTENSION")}`,
};

/** Profile ids of the agents Orangery knows how to connect to its MCP server. */
export const MCP_AGENTS = Object.keys(MCP_FLAGS);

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

// Claude tabs each keep their own conversation: Orangery starts it under the
// tab's id and resumes that id, so profiles show plain `claude` and
// `claude --resume`.
const TAB = q("ORANGERY_TAB_ID");
/** The conversation to resume: the one Claude last reported for the tab (its SessionStart hook), else the tab's id. */
const CLAUDE_SESSION = q("ORANGERY_CLAUDE_SESSION");
/** Claude settings with that hook (written by the app, set in every session). */
const CLAUDE_SETTINGS = q("ORANGERY_CLAUDE_SETTINGS");
const PICKS_CONVERSATION = /(^|\s)(--resume|-r|--continue|-c|--session-id|--fork-session)(?=\s|=|$)/;

/** `claude …` → `claude --session-id <tab> …`, unless it already picks a conversation. */
const withTabSession = (command: string) =>
  eachRun("claude", command, (args) => (PICKS_CONVERSATION.test(args) ? args : ` --session-id ${TAB}${args}`));

/** `claude --resume` without an id → `claude --resume <the tab's conversation>`. */
const withTabResume = (command: string) =>
  eachRun("claude", command, (args) => args.replace(/(^|\s)(--resume|-r)(?=\s+-|\s*$)/, `$1$2 ${CLAUDE_SESSION}`));

/** `claude …` → `claude --settings <Orangery's hook> …`, unless it has its own `--settings`. */
const withHook = (command: string) =>
  eachRun("claude", command, (args) => (/(^|\s)--settings(\s|=)/.test(args) ? args : ` --settings ${CLAUDE_SETTINGS}${args}`));

/** Whether a resume command reopens the tab's own conversation (not counting its fallback). */
export const resumesTab = (resume: string) => /^[^|;]*ORANGERY_(TAB_ID|CLAUDE_SESSION)/.test(resume);

/**
 * What a tab runs for a profile's commands: Claude's per-tab conversation,
 * a fresh-start fallback for a per-tab resume, and MCP flags if `mcp`.
 */
export function launch(id: string, command: string, resume: string, mcp: boolean) {
  let run = command;
  let again = resume;
  if (id === "claude") {
    run = withHook(withTabSession(command));
    // A fresh start in the resume command (the user's own fallback) also gets the id.
    again = withHook(withTabSession(withTabResume(resume)));
    if (again && resumesTab(again) && !/\|\||; if \(/.test(again)) again = orElse(again, run);
  }
  const flags = (c: string) => (mcp ? withMcp(id, c) : c);
  return { command: flags(run), resume: flags(again) };
}

/** `command` with the agent's MCP flags added to each run of it. */
export function withMcp(id: string, command: string) {
  const flags = MCP_FLAGS[id];
  if (!flags || !command) return command;
  return command.replace(invocation(id), (_, at: string, pre: string) => `${at}${pre}${flags(id)}`);
}

/**
 * `command` without the MCP flags earlier versions stored in profiles. They
 * weren't always right after the program (`pi --continue -e "…"`), so the
 * text added before and after it is removed wherever it appears.
 */
function stripMcp(id: string, command: string) {
  const flags = MCP_FLAGS[id];
  if (!flags) return { command, found: false };
  const full = flags(id);
  const at = full.indexOf(id);
  const [before, after] = [full.slice(0, at), full.slice(at + id.length)];
  let stripped = command;
  for (const part of [before, after]) if (part) stripped = stripped.split(part).join("");
  return { command: stripped, found: stripped !== command };
}

/**
 * Resume if there is something to resume, otherwise start fresh: e.g.
 * `claude --continue` fails in a folder with no earlier conversation.
 */
const orElse = (resume: string, fresh: string) =>
  isWindows ? `${resume}; if (-not $?) { ${fresh} }` : `${resume} || ${fresh}`;

/** Claude before tab ids; tabs saved with it resume the folder's latest conversation. */
const claudeLegacy = { command: "claude", resume: orElse("claude --continue", "claude") };

export const BUILTIN_PROFILES: Profile[] = [
  {
    id: "claude",
    name: "Claude",
    // The tab id and a fresh-start fallback are added by `launch`.
    command: "claude",
    resume: "claude --resume",
    enabled: false,
    mcp: true,
    sandbox: "host",
    sandboxAllow: [],
    sandboxDeny: [],
    awsProfile: "",
    awsRegion: "",
    sandboxMounts: [],
  },
  {
    id: "codex",
    name: "Codex",
    command: "codex",
    resume: orElse("codex resume --last", "codex"),
    enabled: false,
    mcp: true,
    sandbox: "host",
    sandboxAllow: [],
    sandboxDeny: [],
    awsProfile: "",
    awsRegion: "",
    sandboxMounts: [],
  },
  {
    id: "opencode",
    name: "opencode",
    command: "opencode",
    resume: orElse("opencode --continue", "opencode"),
    enabled: false,
    mcp: true,
    sandbox: "host",
    sandboxAllow: [],
    sandboxDeny: [],
    awsProfile: "",
    awsRegion: "",
    sandboxMounts: [],
  },
  { id: "pi", name: "pi", command: "pi", resume: orElse("pi --continue", "pi"), enabled: false, mcp: true, sandbox: "host", sandboxAllow: [], sandboxDeny: [], awsProfile: "", awsRegion: "", sandboxMounts: [] },
  { id: "shell", name: "Shell", command: "", resume: "", enabled: false, mcp: false, sandbox: "host", sandboxAllow: [], sandboxDeny: [], awsProfile: "", awsRegion: "", sandboxMounts: [] },
];

/**
 * Earlier built-in command/resume pairs (without MCP flags), upgraded in
 * place to the current ones when the user never changed them.
 */
const PREVIOUS_DEFAULTS: Record<string, { command: string[]; resume: string[] }> = {
  claude: {
    command: ["claude", `claude --session-id ${TAB}`, `claude --settings ${CLAUDE_SETTINGS} --session-id ${TAB}`],
    resume: [
      "",
      "claude --continue",
      claudeLegacy.resume,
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

/** Agents Docker Sandboxes' `sbx run` can start (plus `shell` for a plain shell). */
export const SBX_AGENTS = ["claude", "codex", "opencode"];

/**
 * A command's words, for passing as an argument list (a sandbox runs no
 * shell): quotes group, backslashes escape. Null if it uses shell syntax
 * (`&&`, `|`, `;`, redirects, `$VAR`, …) that only a shell understands.
 */
export function splitCommand(command: string): string[] | null {
  const words: string[] = [];
  let word: string | null = null;
  let quote: '"' | "'" | null = null;
  for (let i = 0; i < command.length; i++) {
    const c = command[i];
    if (quote) {
      if (c === quote) quote = null;
      else if (c === "\\" && quote === '"' && i + 1 < command.length) word += command[++i];
      else word += c;
    } else if (c === '"' || c === "'") {
      quote = c;
      word ??= "";
    } else if (c === "\\" && i + 1 < command.length) {
      word = (word ?? "") + command[++i];
    } else if (/\s/.test(c)) {
      if (word !== null) words.push(word);
      word = null;
    } else if (/[;&|<>`$(){}*?]/.test(c)) {
      return null;
    } else {
      word = (word ?? "") + c;
    }
  }
  if (quote) return null;
  if (word !== null) words.push(word);
  return words;
}

/** What a sandboxed tab runs: `sbx run <agent> <folder> -- <args>`. */
export interface SandboxRun {
  provider: "sbx";
  agent: string;
  args: string[];
  /** For a restored tab. Each tab has its own sandbox, so "continue" means its conversation. */
  resumeArgs: string[];
  /** Hosts this agent's sandbox may / may not reach (its own rules). */
  allow?: string[];
  deny?: string[];
  /** Bring Orangery along: the `orangery` script as CLI and `$EDITOR` (while its MCP server runs). */
  inject?: boolean;
  /** Also connect the agent to Orangery's MCP server. */
  mcp?: boolean;
  /** AWS through Orangery's signing proxy, as this host profile. */
  aws?: { profile: string; region: string } | null;
  /** More host folders for the sandbox. */
  mounts?: Mount[];
  /** Why it can't run in a sandbox; the tab shows this instead of starting. */
  error?: string;
}

/** The part of a resume command before its fresh-start fallback. */
const beforeFallback = (resume: string) => resume.split(/\s*\|\|\s*|;\s*if \(-not/)[0].trim();

/** Whether a profile starts an agent (as opposed to a plain shell or other tool). */
export function isAgent(p: Pick<Profile, "id" | "command">) {
  const first = p.command.trim().split(/\s+/)[0];
  return MCP_AGENTS.includes(p.id) || [...SBX_AGENTS, "pi"].includes(first);
}

/** How `p` runs in a Docker Sandbox (agent, args, resume args), or why it can't. */
export function sandboxRun(
  p: Pick<Profile, "command" | "resume"> & Partial<Pick<Profile, "sandboxAllow" | "sandboxDeny" | "sandboxMounts">>,
): SandboxRun {
  const rules = {
    allow: [...(p.sandboxAllow ?? [])],
    deny: [...(p.sandboxDeny ?? [])],
    mounts: (p.sandboxMounts ?? []).map((m) => ({ ...m })),
  };
  const run = sandboxRunOf(p);
  return run.error ? run : { ...run, ...rules };
}

function sandboxRunOf(p: Pick<Profile, "command" | "resume">): SandboxRun {
  const fail = (error: string): SandboxRun => ({ provider: "sbx", agent: "", args: [], resumeArgs: [], error });
  if (!p.command.trim()) return { provider: "sbx", agent: "shell", args: [], resumeArgs: [] };
  const words = splitCommand(p.command);
  if (!words) return fail("Shell syntax (&&, |, ;, $VAR, …) can't run in a sandbox: use a plain command.");
  const [agent, ...args] = words;
  if (!SBX_AGENTS.includes(agent)) {
    return fail(`Docker Sandboxes can run ${SBX_AGENTS.join(", ")} or a plain shell, not ${agent}.`);
  }
  const resume = beforeFallback(p.resume);
  const resumeWords = resume ? splitCommand(resume) : [agent, ...args];
  if (!resumeWords || resumeWords[0] !== agent) return fail(`The resume command must start with ${agent} too.`);
  // Claude's bare --resume opens a picker; in a tab's own sandbox, --continue is its conversation.
  const resumeArgs = resumeWords.slice(1).map((w) => (agent === "claude" && w === "--resume" ? "--continue" : w));
  return { provider: "sbx", agent, args, resumeArgs };
}

/**
 * What a new tab runs for `p` (see `launch`). In a sandbox, an argument list
 * for `sbx run` instead, without Orangery's MCP flags (unreachable there).
 * `requireSandbox` puts every agent in one; `mcp` false leaves the flags off.
 */
export function sessionProfile(
  p: Profile,
  opts: { requireSandbox?: boolean; mcp?: boolean } = {},
): SessionProfile {
  const sandboxed = p.sandbox === "sbx" || (opts.requireSandbox === true && isAgent(p));
  if (sandboxed) {
    const run = sandboxRun(p);
    // Orangery comes along while its MCP server runs; the agent connects if its toggle is on.
    const inject = opts.mcp !== false;
    const mcp = inject && p.mcp && SBX_AGENTS.includes(run.agent);
    // AWS rides on the same proxy as the rest of Orangery: off with it.
    const aws = inject && p.awsProfile && p.awsRegion ? { profile: p.awsProfile, region: p.awsRegion } : null;
    return { name: p.name, command: p.command, resume: p.resume, sandbox: run.error ? run : { ...run, inject, mcp, aws } };
  }
  const mcp = p.mcp && MCP_AGENTS.includes(p.id) && opts.mcp !== false;
  return { name: p.name, ...launch(p.id, p.command, p.resume, mcp) };
}

/** A tab's copy of what its profile runs. */
export interface SessionProfile {
  name: string;
  command: string;
  resume: string;
  sandbox?: SandboxRun;
}

export const DEFAULTS: SettingsData = {
  profiles: structuredClone(BUILTIN_PROFILES),
  startup: null,
  reopenLastFolder: true,
  theme: "system",
  uiFont: "geist",
  terminalFontSize: 13,
  uiScale: 100,
  editorVim: false,
  requireSandbox: false,
  mcpServer: true,
  notifications: true,
  builtins: BUILTIN_PROFILES.map((p) => p.id),
};

/** A number or numeric string; NaN for anything else (`Number(null)` is 0). */
function toNumber(v: unknown) {
  return typeof v === "number" || (typeof v === "string" && v.trim() !== "") ? Number(v) : NaN;
}

/**
 * A command saved before the app was renamed from Pitwall: its variables
 * (`$PITWALL_TAB_ID`, …) and Codex's MCP server entry have new names.
 */
export const renamed = (command: string) =>
  command.replace(/\bPITWALL_/g, "ORANGERY_").replace(/\bmcp_servers\.pitwall\./g, "mcp_servers.orangery.");

/** Fills in defaults and drops anything malformed, so old files keep loading. */
export function normalize(raw: unknown): SettingsData {
  const data = (raw ?? {}) as Partial<SettingsData>;
  const profiles = Array.isArray(data.profiles)
    ? data.profiles
        .filter((p) => p && typeof p.name === "string" && typeof p.command === "string")
        .map((p) => {
          const id = typeof p.id === "string" ? p.id : newId();
          // Profiles from before the MCP toggle carry the flags in their commands.
          const command = stripMcp(id, renamed(p.command));
          const resume = typeof p.resume === "string" ? stripMcp(id, renamed(p.resume)) : undefined;
          const found = command.found || !!resume?.found;
          return upgradeBuiltin({
            id,
            name: p.name,
            command: command.command,
            resume: resume?.command,
            enabled: p.enabled === true,
            mcp: typeof p.mcp === "boolean" ? p.mcp : found ? true : undefined,
            sandbox: p.sandbox === "sbx" ? "sbx" : "host",
            sandboxAllow: hostList(p.sandboxAllow),
            sandboxDeny: hostList(p.sandboxDeny),
            awsProfile: typeof p.awsProfile === "string" && validAwsProfile(p.awsProfile) ? p.awsProfile : "",
            awsRegion: typeof p.awsRegion === "string" && validAwsRegion(p.awsRegion) ? p.awsRegion : "",
            sandboxMounts: mountList(p.sandboxMounts),
          });
        })
    : structuredClone(DEFAULTS.profiles);
  // Offer built-ins added since the file was written; files from before this
  // field existed had seen Claude and Shell.
  const seen = Array.isArray(data.builtins) ? data.builtins.filter((b) => typeof b === "string") : ["claude", "shell"];
  if (Array.isArray(data.profiles)) {
    for (const b of BUILTIN_PROFILES) {
      if (!seen.includes(b.id) && !profiles.some((p) => p.id === b.id)) {
        const shell = profiles.findIndex((p) => p.id === "shell");
        profiles.splice(shell < 0 ? profiles.length : shell, 0, structuredClone(b));
      }
    }
  }
  const startup = profiles.some((p) => p.id === data.startup) ? data.startup! : null;
  const size = toNumber(data.terminalFontSize);
  const scale = toNumber(data.uiScale);
  return {
    profiles,
    startup,
    reopenLastFolder:
      typeof data.reopenLastFolder === "boolean" ? data.reopenLastFolder : DEFAULTS.reopenLastFolder,
    theme: typeof data.theme === "string" && THEME_IDS.includes(data.theme) ? data.theme : "system",
    uiFont: data.uiFont === "system" || data.uiFont === "mono" ? data.uiFont : "geist",
    terminalFontSize: Number.isFinite(size)
      ? Math.min(FONT_SIZE.max, Math.max(FONT_SIZE.min, Math.round(size)))
      : DEFAULTS.terminalFontSize,
    uiScale: Number.isFinite(scale)
      ? Math.min(UI_SCALE.max, Math.max(UI_SCALE.min, Math.round(scale)))
      : DEFAULTS.uiScale,
    editorVim: data.editorVim === true,
    requireSandbox: data.requireSandbox === true,
    mcpServer: data.mcpServer !== false,
    notifications: typeof data.notifications === "boolean" ? data.notifications : DEFAULTS.notifications,
    builtins: [...new Set([...BUILTIN_PROFILES.map((p) => p.id), ...seen])],
  };
}

/**
 * A saved tab's command/resume pair, upgraded if it is an earlier default of
 * a built-in (tabs keep a copy of what they were opened with, MCP flags
 * included).
 *
 * `legacy`: the tab was saved before tab ids. Its conversation wasn't started
 * under its tab id, so Claude tabs keep resuming the folder's latest
 * conversation instead of switching to `--resume $ORANGERY_TAB_ID`.
 */
export function upgradeSnapshot<T extends { command: string; resume: string }>(p: T, legacy = false): T {
  if (renamed(p.command) !== p.command || renamed(p.resume) !== p.resume) {
    p = { ...p, command: renamed(p.command), resume: renamed(p.resume) };
  }
  for (const [id, old] of Object.entries(PREVIOUS_DEFAULTS)) {
    const command = stripMcp(id, p.command).command;
    const resume = stripMcp(id, p.resume).command;
    if (old.command.includes(command) && old.resume.includes(resume)) {
      if (legacy && id === "claude") {
        return { ...p, command: withMcp(id, claudeLegacy.command), resume: withMcp(id, claudeLegacy.resume) };
      }
      const now = BUILTIN_PROFILES.find((b) => b.id === id)!;
      return { ...p, ...launch(id, now.command, now.resume, true) };
    }
  }
  return p;
}

/**
 * Upgrades a built-in the user never changed to its current commands. A
 * missing `resume` (files from before it existed) gets the built-in's default.
 * `mcp` undefined: on for an upgraded built-in (old defaults had the flags),
 * else off.
 */
function upgradeBuiltin(
  p: Omit<Profile, "resume" | "mcp"> & { resume?: string; mcp?: boolean },
): Profile {
  const old = PREVIOUS_DEFAULTS[p.id];
  const now = BUILTIN_PROFILES.find((b) => b.id === p.id);
  if (old && now && old.command.includes(p.command) && old.resume.includes(p.resume ?? "")) {
    return { ...p, command: now.command, resume: now.resume, mcp: p.mcp ?? true };
  }
  const isNow = now && p.command === now.command && (p.resume ?? now.resume) === now.resume;
  return { ...p, resume: p.resume ?? now?.resume ?? "", mcp: p.mcp ?? (isNow ? now.mcp : false) };
}

/** Settings shared through props; persisted to <app config>/settings.json. */
export class Settings {
  profiles = $state<Profile[]>(structuredClone(DEFAULTS.profiles));
  startup = $state<string | null>(DEFAULTS.startup);
  reopenLastFolder = $state(DEFAULTS.reopenLastFolder);
  theme = $state<Theme>(DEFAULTS.theme);
  uiFont = $state<UiFont>(DEFAULTS.uiFont);
  terminalFontSize = $state(DEFAULTS.terminalFontSize);
  uiScale = $state(DEFAULTS.uiScale);
  editorVim = $state(DEFAULTS.editorVim);
  requireSandbox = $state(DEFAULTS.requireSandbox);
  mcpServer = $state(DEFAULTS.mcpServer);
  /** Whether the MCP server actually runs (the setting applies at the next start). */
  mcpRunning = $state(true);
  notifications = $state(DEFAULTS.notifications);
  builtins: string[] = [...DEFAULTS.builtins];
  error = $state<string | null>(null);

  async load() {
    try {
      const raw = await invoke<unknown>("load_state", { name: "settings" });
      this.apply(normalize(raw));
      // Write the defaults on first start, so `orangery profile …` has the
      // built-in profiles to work with.
      if (raw == null) await invoke("save_state", { name: "settings", value: this.snapshot() }).catch(() => {});
    } catch (e) {
      this.error = `Settings file could not be read, using defaults: ${e}`;
    }
  }

  /**
   * Re-reads the file after something else changed it (`orangery settings`,
   * a hand edit). Returns profiles that weren't there before, so the user
   * hears about commands added behind their back. A file that can't be
   * read keeps the current settings.
   */
  async reload(): Promise<Profile[]> {
    let raw: unknown;
    try {
      raw = await invoke<unknown>("load_state", { name: "settings" });
    } catch {
      return [];
    }
    if (raw == null) return [];
    const before = new Set(this.profiles.map((p) => p.id));
    const next = normalize(raw);
    this.apply(next);
    this.error = null;
    return next.profiles.filter((p) => !before.has(p.id));
  }

  async save(data: SettingsData) {
    const next = normalize(data);
    await invoke("save_state", { name: "settings", value: next });
    this.apply(next);
    this.error = null;
  }

  snapshot(): SettingsData {
    return structuredClone({
      profiles: $state.snapshot(this.profiles),
      startup: this.startup,
      reopenLastFolder: this.reopenLastFolder,
      theme: this.theme,
      uiFont: this.uiFont,
      terminalFontSize: this.terminalFontSize,
      uiScale: this.uiScale,
      editorVim: this.editorVim,
      requireSandbox: this.requireSandbox,
      mcpServer: this.mcpServer,
      notifications: this.notifications,
      builtins: [...this.builtins],
    });
  }

  profile(id: string | null) {
    return this.profiles.find((p) => p.id === id) ?? null;
  }

  /** Profiles shown in the + menu, in order. */
  get enabled() {
    return this.profiles.filter((p) => p.enabled);
  }

  /** The profile to open on start, if it is enabled. */
  startupProfile() {
    const p = this.profile(this.startup);
    return p?.enabled ? p : null;
  }

  private apply(data: SettingsData) {
    this.profiles = data.profiles;
    this.startup = data.startup;
    this.reopenLastFolder = data.reopenLastFolder;
    this.theme = data.theme;
    this.uiFont = data.uiFont;
    this.terminalFontSize = data.terminalFontSize;
    this.uiScale = data.uiScale;
    this.editorVim = data.editorVim;
    this.requireSandbox = data.requireSandbox;
    this.mcpServer = data.mcpServer;
    this.notifications = data.notifications;
    this.builtins = data.builtins;
  }
}

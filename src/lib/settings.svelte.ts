import { awsProfileList, awsRun, validAwsProfile, type AwsProfile, type AwsRun } from "./aws-profiles";
import { loadState, saveState } from "./ipc";
import {
  ADAPTERS,
  AGENT_KINDS,
  agentOfSandbox,
  detectAgent,
  isAgentKind,
  launch,
  orElse,
  PREVIOUS_DEFAULTS,
  stripMcp,
  validAgentField,
  withMcp,
  type AgentField,
} from "./agents";
import { DEFAULT_PROVIDER, isProvider, providerOf, type ProviderId } from "./sandbox-providers";
import { THEME_IDS } from "./themes";

export { detectAgent, launch, resumesTab, withMcp } from "./agents";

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
   * Which agent it runs (see agents.ts), when detecting it from the command
   * isn't right: a wrapper script, or `none` for no agent handling at all.
   * Missing: detected from the program the command starts.
   */
  agent?: AgentField;
  /**
   * Agents (see agents.ts): connect to Orangery's MCP server, by adding its
   * flags when the session starts. Ignored for other profiles.
   */
  mcp: boolean;
  /** Where it runs: on this machine, or with a sandbox provider (`sbx`: Docker Sandboxes, installed separately). */
  sandbox: Sandbox;
  /** In a sandbox: hosts this agent may also reach, on top of sbx's global policy. */
  sandboxAllow: string[];
  /** In a sandbox: hosts this agent may not reach. */
  sandboxDeny: string[];
  /**
   * In a sandbox: AWS through Orangery, signed on this computer with these
   * host profiles' credentials (empty: no AWS). The secrets never enter it.
   */
  awsProfiles: AwsProfile[];
  /** The one used when the agent names none (empty: the first; see `awsDefaultOf`). */
  awsDefault: string;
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
  return name.length > 0 && name.length <= 253 && /^[A-Za-z0-9.-]+$/.test(name) && !/^[-.]|[-.]$|\.\./.test(name);
}

/** Valid, distinct hosts from a saved list. */
const hostList = (v: unknown) =>
  Array.isArray(v) ? [...new Set(v.filter((h): h is string => typeof h === "string" && validHost(h)))] : [];

export type Sandbox = "host" | ProviderId;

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

/** Agents Orangery knows how to connect to its MCP server. */
export const MCP_AGENTS: string[] = [...AGENT_KINDS];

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
    awsProfiles: [],
    awsDefault: "",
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
    awsProfiles: [],
    awsDefault: "",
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
    awsProfiles: [],
    awsDefault: "",
    sandboxMounts: [],
  },
  {
    id: "pi",
    name: "pi",
    command: "pi",
    resume: orElse("pi --continue", "pi"),
    enabled: false,
    mcp: true,
    sandbox: "host",
    sandboxAllow: [],
    sandboxDeny: [],
    awsProfiles: [],
    awsDefault: "",
    sandboxMounts: [],
  },
  {
    id: "shell",
    name: "Shell",
    command: "",
    resume: "",
    enabled: false,
    mcp: false,
    sandbox: "host",
    sandboxAllow: [],
    sandboxDeny: [],
    awsProfiles: [],
    awsDefault: "",
    sandboxMounts: [],
  },
];

/** Agents Docker Sandboxes' `sbx run` can start (plus `shell` for a plain shell). */
export const SBX_AGENTS = providerOf("sbx")!.agents.filter((a) => a !== "shell");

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

/** What a sandboxed tab runs: e.g. `sbx run <agent> <folder> -- <args>`. */
export interface SandboxRun {
  provider: ProviderId;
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
  /** AWS through Orangery's signing proxy, as these host profiles. */
  aws?: AwsRun | null;
  /** More host folders for the sandbox. */
  mounts?: Mount[];
  /** Why it can't run in a sandbox; the tab shows this instead of starting. */
  error?: string;
}

/** The part of a resume command before its fresh-start fallback. */
const beforeFallback = (resume: string) => resume.split(/\s*\|\|\s*|;\s*if \(-not/)[0].trim();

/** Whether a profile starts an agent (as opposed to a plain shell or other tool). */
export function isAgent(p: Pick<Profile, "command" | "agent">) {
  return detectAgent(p) !== null;
}

/** How `p` runs with sandbox `provider` (agent, args, resume args), or why it can't. */
export function sandboxRun(
  p: Pick<Profile, "command" | "resume" | "agent"> &
    Partial<Pick<Profile, "sandboxAllow" | "sandboxDeny" | "sandboxMounts">>,
  provider: ProviderId = DEFAULT_PROVIDER,
): SandboxRun {
  const rules = {
    allow: [...(p.sandboxAllow ?? [])],
    deny: [...(p.sandboxDeny ?? [])],
    mounts: (p.sandboxMounts ?? []).map((m) => ({ ...m })),
  };
  const run = sandboxRunOf(p, provider);
  return run.error ? run : { ...run, ...rules };
}

function sandboxRunOf(p: Pick<Profile, "command" | "resume" | "agent">, provider: ProviderId): SandboxRun {
  const fail = (error: string): SandboxRun => ({ provider, agent: "", args: [], resumeArgs: [], error });
  if (!p.command.trim()) return { provider, agent: "shell", args: [], resumeArgs: [] };
  const words = splitCommand(p.command);
  if (!words) return fail("Shell syntax (&&, |, ;, $VAR, …) can't run in a sandbox: use a plain command.");
  const [program, ...args] = words;
  const { name, agents } = providerOf(provider)!;
  // Assignments (`FOO=1 claude`) need a shell, which a sandbox doesn't run.
  const kind = program.includes("=") ? null : detectAgent(p);
  const agent = kind && ADAPTERS[kind].sandbox;
  if (!kind || !agent || !agents.includes(agent)) {
    const can = agents.filter((a) => a !== "shell");
    return fail(`${name} can run ${can.join(", ")} or a plain shell, not ${program}.`);
  }
  const resume = beforeFallback(p.resume);
  const resumeWords = resume ? splitCommand(resume) : words;
  if (!resumeWords || resumeWords[0] !== program) return fail(`The resume command must start with ${program} too.`);
  const resumeArg = ADAPTERS[kind].sandboxResumeArg ?? ((w: string) => w);
  return { provider, agent, args, resumeArgs: resumeWords.slice(1).map(resumeArg) };
}

/**
 * What a new tab runs for `p` (see `launch`). In a sandbox, an argument list
 * for `sbx run` instead, without Orangery's MCP flags (unreachable there).
 * `requireSandbox` puts every agent in one; `mcp` false leaves the flags off.
 */
export function sessionProfile(p: Profile, opts: { requireSandbox?: boolean; mcp?: boolean } = {}): SessionProfile {
  const sandboxed = p.sandbox !== "host" || (opts.requireSandbox === true && isAgent(p));
  if (sandboxed) {
    const run = sandboxRun(p, p.sandbox === "host" ? DEFAULT_PROVIDER : p.sandbox);
    // Orangery comes along while its MCP server runs; the agent connects if its toggle is on.
    const inject = opts.mcp !== false;
    const mcp = inject && p.mcp && agentOfSandbox(run.agent) !== null;
    // AWS rides on the same proxy as the rest of Orangery: off with it.
    const aws = inject ? awsRun(p.awsProfiles ?? [], p.awsDefault ?? "") : null;
    return {
      id: p.id,
      name: p.name,
      command: p.command,
      resume: p.resume,
      sandbox: run.error ? run : { ...run, inject, mcp, aws },
    };
  }
  const kind = detectAgent(p);
  const mcp = p.mcp && kind !== null && opts.mcp !== false;
  const run = launch(kind, p.command, p.resume, mcp, kind !== null && p.agent === kind);
  const added = run.command !== p.command || run.resume !== p.resume;
  return {
    id: p.id,
    name: p.name,
    ...run,
    ...(p.agent && { agent: p.agent }),
    ...(added && { plain: { command: p.command, resume: p.resume } }),
  };
}

/** A tab's copy of what its profile runs. */
export interface SessionProfile {
  /** The profile the tab came from (missing in tabs saved before it was kept). */
  id?: string;
  name: string;
  command: string;
  resume: string;
  /** The profile's own `agent` field, if it had one. */
  agent?: AgentField;
  sandbox?: SandboxRun;
  /**
   * The profile's own commands, without what Orangery adds (see `launch`):
   * what a tab can run instead if the agent refuses one of Orangery's options.
   */
  plain?: { command: string; resume: string };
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
            ...(validAgentField(p.agent) && { agent: p.agent }),
            mcp: typeof p.mcp === "boolean" ? p.mcp : found ? true : undefined,
            sandbox: isProvider(p.sandbox) ? p.sandbox : "host",
            sandboxAllow: hostList(p.sandboxAllow),
            sandboxDeny: hostList(p.sandboxDeny),
            // Files from before several AWS profiles have `awsProfile` and `awsRegion`.
            awsProfiles: awsProfileList(p.awsProfiles, p as unknown as Record<string, unknown>),
            awsDefault: typeof p.awsDefault === "string" && validAwsProfile(p.awsDefault) ? p.awsDefault : "",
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
    reopenLastFolder: typeof data.reopenLastFolder === "boolean" ? data.reopenLastFolder : DEFAULTS.reopenLastFolder,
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
  for (const kind of AGENT_KINDS) {
    const old = PREVIOUS_DEFAULTS[kind];
    const command = stripMcp(kind, p.command).command;
    const resume = stripMcp(kind, p.resume).command;
    if (old.command.includes(command) && old.resume.includes(resume)) {
      const before = ADAPTERS[kind].legacy;
      if (legacy && before) {
        return { ...p, command: withMcp(kind, before.command), resume: withMcp(kind, before.resume) };
      }
      const now = BUILTIN_PROFILES.find((b) => b.id === kind)!;
      return { ...p, ...launch(kind, now.command, now.resume, true) };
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
function upgradeBuiltin(p: Omit<Profile, "resume" | "mcp"> & { resume?: string; mcp?: boolean }): Profile {
  const old = isAgentKind(p.id) ? PREVIOUS_DEFAULTS[p.id] : undefined;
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
      const raw = await loadState("settings");
      this.apply(normalize(raw));
      // Write the defaults on first start, so `orangery profile …` has the
      // built-in profiles to work with.
      if (raw == null) await saveState("settings", this.snapshot()).catch(() => {});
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
      raw = await loadState("settings");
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
    await saveState("settings", next);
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

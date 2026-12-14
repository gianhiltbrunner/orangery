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
   * Known agents (see `MCP_AGENTS`): connect to Pitwall's MCP server, by
   * adding its flags when the session starts. Ignored for other profiles.
   */
  mcp: boolean;
}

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

// Each known agent connects to Pitwall's MCP server through variables that
// Pitwall sets in every session (see src-tauri/src/agents.rs). The flags are
// added when a session starts (`withMcp`), so profiles show the plain command.
// Codex parses `-c` values as TOML and falls back to a plain string, so no
// quoting needed.
const MCP_FLAGS: Record<string, (program: string) => string> = {
  claude: (p) => `${p} --mcp-config ${q("PITWALL_MCP_CONFIG")}`,
  codex: (p) =>
    `${p} -c mcp_servers.pitwall.url=${v("PITWALL_MCP_URL")} -c mcp_servers.pitwall.bearer_token_env_var=PITWALL_MCP_TOKEN`,
  opencode: (p) =>
    isWindows
      ? `$env:OPENCODE_CONFIG_CONTENT=${v("PITWALL_OPENCODE_CONFIG")}; ${p}`
      : `OPENCODE_CONFIG_CONTENT=${q("PITWALL_OPENCODE_CONFIG")} ${p}`,
  pi: (p) => `${p} -e ${q("PITWALL_PI_EXTENSION")}`,
};

/** Profile ids of the agents Pitwall knows how to connect to its MCP server. */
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

// Claude tabs each keep their own conversation: Pitwall starts it under the
// tab's id and resumes that id, so profiles show plain `claude` and
// `claude --resume`.
const TAB = q("PITWALL_TAB_ID");
const PICKS_CONVERSATION = /(^|\s)(--resume|-r|--continue|-c|--session-id|--fork-session)(?=\s|=|$)/;

/** `claude …` → `claude --session-id <tab> …`, unless it already picks a conversation. */
const withTabSession = (command: string) =>
  eachRun("claude", command, (args) => (PICKS_CONVERSATION.test(args) ? args : ` --session-id ${TAB}${args}`));

/** `claude --resume` without an id → `claude --resume <tab>`. */
const withTabResume = (command: string) =>
  eachRun("claude", command, (args) => args.replace(/(^|\s)(--resume|-r)(?=\s+-|\s*$)/, `$1$2 ${TAB}`));

/** Whether a resume command reopens the tab's own conversation (not counting its fallback). */
export const resumesTab = (resume: string) => /^[^|;]*PITWALL_TAB_ID/.test(resume);

/**
 * What a tab runs for a profile's commands: Claude's per-tab conversation,
 * a fresh-start fallback for a per-tab resume, and MCP flags if `mcp`.
 */
export function launch(id: string, command: string, resume: string, mcp: boolean) {
  let run = command;
  let again = resume;
  if (id === "claude") {
    run = withTabSession(command);
    // A fresh start in the resume command (the user's own fallback) also gets the id.
    again = withTabSession(withTabResume(resume));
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
  },
  {
    id: "codex",
    name: "Codex",
    command: "codex",
    resume: orElse("codex resume --last", "codex"),
    enabled: false,
    mcp: true,
  },
  {
    id: "opencode",
    name: "opencode",
    command: "opencode",
    resume: orElse("opencode --continue", "opencode"),
    enabled: false,
    mcp: true,
  },
  { id: "pi", name: "pi", command: "pi", resume: orElse("pi --continue", "pi"), enabled: false, mcp: true },
  { id: "shell", name: "Shell", command: "", resume: "", enabled: false, mcp: false },
];

/**
 * Earlier built-in command/resume pairs (without MCP flags), upgraded in
 * place to the current ones when the user never changed them.
 */
const PREVIOUS_DEFAULTS: Record<string, { command: string[]; resume: string[] }> = {
  claude: {
    command: ["claude", `claude --session-id ${TAB}`],
    resume: [
      "",
      "claude --continue",
      claudeLegacy.resume,
      orElse(`claude --resume ${TAB}`, `claude --session-id ${TAB}`),
    ],
  },
  codex: { command: ["codex"], resume: ["codex resume --last"] },
  opencode: { command: ["opencode"], resume: ["opencode --continue"] },
  pi: { command: ["pi"], resume: ["pi --continue"] },
};

/** What a new tab runs for `p` (see `launch`). */
export function sessionProfile(p: Profile) {
  return { name: p.name, ...launch(p.id, p.command, p.resume, p.mcp && MCP_AGENTS.includes(p.id)) };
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
  notifications: true,
  builtins: BUILTIN_PROFILES.map((p) => p.id),
};

/** A number or numeric string; NaN for anything else (`Number(null)` is 0). */
function toNumber(v: unknown) {
  return typeof v === "number" || (typeof v === "string" && v.trim() !== "") ? Number(v) : NaN;
}

/** Fills in defaults and drops anything malformed, so old files keep loading. */
export function normalize(raw: unknown): SettingsData {
  const data = (raw ?? {}) as Partial<SettingsData>;
  const profiles = Array.isArray(data.profiles)
    ? data.profiles
        .filter((p) => p && typeof p.name === "string" && typeof p.command === "string")
        .map((p) => {
          const id = typeof p.id === "string" ? p.id : newId();
          // Profiles from before the MCP toggle carry the flags in their commands.
          const command = stripMcp(id, p.command);
          const resume = typeof p.resume === "string" ? stripMcp(id, p.resume) : undefined;
          const found = command.found || !!resume?.found;
          return upgradeBuiltin({
            id,
            name: p.name,
            command: command.command,
            resume: resume?.command,
            enabled: p.enabled === true,
            mcp: typeof p.mcp === "boolean" ? p.mcp : found ? true : undefined,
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
 * conversation instead of switching to `--resume $PITWALL_TAB_ID`.
 */
export function upgradeSnapshot<T extends { command: string; resume: string }>(p: T, legacy = false): T {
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
function upgradeBuiltin(p: Omit<Profile, "resume" | "mcp"> & { resume?: string; mcp?: boolean }): Profile {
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
  notifications = $state(DEFAULTS.notifications);
  builtins: string[] = [...DEFAULTS.builtins];
  error = $state<string | null>(null);

  async load() {
    try {
      const raw = await invoke<unknown>("load_state", { name: "settings" });
      this.apply(normalize(raw));
      // Write the defaults on first start, so `pitwall profile …` has the
      // built-in profiles to work with.
      if (raw == null) await invoke("save_state", { name: "settings", value: this.snapshot() }).catch(() => {});
    } catch (e) {
      this.error = `Settings file could not be read, using defaults: ${e}`;
    }
  }

  /**
   * Re-reads the file after something else changed it (`pitwall settings`,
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
    this.notifications = data.notifications;
    this.builtins = data.builtins;
  }
}

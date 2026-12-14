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

// Each built-in agent connects to Pitwall's MCP server through variables that
// Pitwall sets in every session (see src-tauri/src/agents.rs). Codex parses
// `-c` values as TOML and falls back to a plain string, so no quoting needed.
const codexMcp = `-c mcp_servers.pitwall.url=${v("PITWALL_MCP_URL")} -c mcp_servers.pitwall.bearer_token_env_var=PITWALL_MCP_TOKEN`;
const opencodeEnv = isWindows
  ? `$env:OPENCODE_CONFIG_CONTENT=${v("PITWALL_OPENCODE_CONFIG")}; `
  : `OPENCODE_CONFIG_CONTENT=${q("PITWALL_OPENCODE_CONFIG")} `;

/**
 * Resume if there is something to resume, otherwise start fresh: e.g.
 * `claude --continue` fails in a folder with no earlier conversation.
 */
const orElse = (resume: string, fresh: string) =>
  isWindows ? `${resume}; if (-not $?) { ${fresh} }` : `${resume} || ${fresh}`;

// Each tab starts its own conversation under its tab id and resumes exactly
// that one, so several Claude tabs in one folder all come back.
const claude = `claude --session-id ${q("PITWALL_TAB_ID")} --mcp-config ${q("PITWALL_MCP_CONFIG")}`;
/** The built-in before tab ids; tabs saved with it resume the folder's latest conversation. */
const claudeLegacy = `claude --mcp-config ${q("PITWALL_MCP_CONFIG")}`;
const claudeLegacyResume = orElse(`claude --continue --mcp-config ${q("PITWALL_MCP_CONFIG")}`, claudeLegacy);
const codex = `codex ${codexMcp}`;
const opencode = `${opencodeEnv}opencode`;
const pi = `pi -e ${q("PITWALL_PI_EXTENSION")}`;

export const BUILTIN_PROFILES: Profile[] = [
  {
    id: "claude",
    name: "Claude",
    command: claude,
    resume: orElse(`claude --resume ${q("PITWALL_TAB_ID")} --mcp-config ${q("PITWALL_MCP_CONFIG")}`, claude),
    enabled: false,
  },
  { id: "codex", name: "Codex", command: codex, resume: orElse(`${codex} resume --last`, codex), enabled: false },
  {
    id: "opencode",
    name: "opencode",
    command: opencode,
    resume: orElse(`${opencode} --continue`, opencode),
    enabled: false,
  },
  {
    id: "pi",
    name: "pi",
    command: pi,
    resume: orElse(`pi --continue -e ${q("PITWALL_PI_EXTENSION")}`, pi),
    enabled: false,
  },
  { id: "shell", name: "Shell", command: "", resume: "", enabled: false },
];

/**
 * Earlier built-in command/resume pairs, upgraded in place to the current
 * ones when the user never changed them.
 */
const PREVIOUS_DEFAULTS: Record<string, { command: string[]; resume: string[] }> = {
  claude: {
    command: ["claude", claudeLegacy],
    resume: ["", "claude --continue", `claude --continue --mcp-config ${q("PITWALL_MCP_CONFIG")}`, claudeLegacyResume],
  },
  codex: { command: [codex], resume: [`${codex} resume --last`] },
  opencode: { command: [opencode], resume: [`${opencode} --continue`] },
  pi: { command: [pi], resume: [`pi --continue -e ${q("PITWALL_PI_EXTENSION")}`] },
};

export const DEFAULTS: SettingsData = {
  profiles: structuredClone(BUILTIN_PROFILES),
  startup: null,
  reopenLastFolder: true,
  theme: "system",
  uiFont: "geist",
  terminalFontSize: 13,
  uiScale: 100,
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
        .map((p) => ({
          id: typeof p.id === "string" ? p.id : newId(),
          name: p.name,
          command: p.command,
          resume: typeof p.resume === "string" ? p.resume : undefined,
          enabled: p.enabled === true,
        }))
        .map(upgradeBuiltin)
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
    notifications: typeof data.notifications === "boolean" ? data.notifications : DEFAULTS.notifications,
    builtins: [...new Set([...BUILTIN_PROFILES.map((p) => p.id), ...seen])],
  };
}

/**
 * A saved tab's command/resume pair, upgraded if it is an earlier default of
 * a built-in (tabs keep a copy of the profile they were opened with).
 *
 * `legacy`: the tab was saved before tab ids. Its conversation wasn't started
 * under its tab id, so Claude tabs keep resuming the folder's latest
 * conversation instead of switching to `--resume $PITWALL_TAB_ID`.
 */
export function upgradeSnapshot<T extends { command: string; resume: string }>(p: T, legacy = false): T {
  for (const [id, old] of Object.entries(PREVIOUS_DEFAULTS)) {
    const now = BUILTIN_PROFILES.find((b) => b.id === id)!;
    if (old.command.includes(p.command) && old.resume.includes(p.resume)) {
      if (legacy && id === "claude") return { ...p, command: claudeLegacy, resume: claudeLegacyResume };
      return { ...p, command: now.command, resume: now.resume };
    }
  }
  return p;
}

/**
 * Upgrades a built-in the user never changed to its current commands. A
 * missing `resume` (files from before it existed) gets the built-in's default.
 */
function upgradeBuiltin(p: Omit<Profile, "resume"> & { resume?: string }): Profile {
  const old = PREVIOUS_DEFAULTS[p.id];
  const now = BUILTIN_PROFILES.find((b) => b.id === p.id);
  if (old && now && old.command.includes(p.command) && old.resume.includes(p.resume ?? "")) {
    return { ...p, command: now.command, resume: now.resume };
  }
  return { ...p, resume: p.resume ?? now?.resume ?? "" };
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
    this.notifications = data.notifications;
    this.builtins = data.builtins;
  }
}

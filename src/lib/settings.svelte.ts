import { invoke } from "@tauri-apps/api/core";

/** A kind of session the user can open: a command typed into a login shell. */
export interface Profile {
  id: string;
  name: string;
  /** Empty means a plain shell. */
  command: string;
  /** Used instead of `command` when a tab is restored after a restart; empty = command. */
  resume: string;
}

export type Theme = "system" | "light" | "dark";

export interface SettingsData {
  profiles: Profile[];
  /** Profile opened when the app starts; null opens nothing. */
  startup: string | null;
  reopenLastFolder: boolean;
  theme: Theme;
  terminalFontSize: number;
  /** Notify when a session you can't see needs you. */
  notifications: boolean;
}

export const newId = () => Math.random().toString(36).slice(2, 10);

export const FONT_SIZE = { min: 9, max: 24 };

export const DEFAULTS: SettingsData = {
  profiles: [
    { id: "claude", name: "Claude", command: "claude", resume: "claude --continue" },
    { id: "shell", name: "Shell", command: "", resume: "" },
  ],
  startup: "shell",
  reopenLastFolder: true,
  theme: "system",
  terminalFontSize: 13,
  notifications: true,
};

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
          // Files from before `resume` existed get the built-in profile's default.
          resume:
            typeof p.resume === "string" ? p.resume : (DEFAULTS.profiles.find((d) => d.id === p.id)?.resume ?? ""),
        }))
    : structuredClone(DEFAULTS.profiles);
  const startup =
    data.startup === undefined
      ? DEFAULTS.startup
      : profiles.some((p) => p.id === data.startup)
        ? data.startup
        : null;
  const size = Number(data.terminalFontSize);
  return {
    profiles,
    startup,
    reopenLastFolder:
      typeof data.reopenLastFolder === "boolean" ? data.reopenLastFolder : DEFAULTS.reopenLastFolder,
    theme: data.theme === "light" || data.theme === "dark" ? data.theme : "system",
    terminalFontSize: Number.isFinite(size)
      ? Math.min(FONT_SIZE.max, Math.max(FONT_SIZE.min, Math.round(size)))
      : DEFAULTS.terminalFontSize,
    notifications: typeof data.notifications === "boolean" ? data.notifications : DEFAULTS.notifications,
  };
}

/** Settings shared through props; persisted to <app config>/settings.json. */
export class Settings {
  profiles = $state<Profile[]>(structuredClone(DEFAULTS.profiles));
  startup = $state<string | null>(DEFAULTS.startup);
  reopenLastFolder = $state(DEFAULTS.reopenLastFolder);
  theme = $state<Theme>(DEFAULTS.theme);
  terminalFontSize = $state(DEFAULTS.terminalFontSize);
  notifications = $state(DEFAULTS.notifications);
  error = $state<string | null>(null);

  async load() {
    try {
      this.apply(normalize(await invoke<unknown>("load_state", { name: "settings" })));
    } catch (e) {
      this.error = `Settings file could not be read, using defaults: ${e}`;
    }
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
      terminalFontSize: this.terminalFontSize,
      notifications: this.notifications,
    });
  }

  profile(id: string | null) {
    return this.profiles.find((p) => p.id === id) ?? null;
  }

  private apply(data: SettingsData) {
    this.profiles = data.profiles;
    this.startup = data.startup;
    this.reopenLastFolder = data.reopenLastFolder;
    this.theme = data.theme;
    this.terminalFontSize = data.terminalFontSize;
    this.notifications = data.notifications;
  }
}

import { invoke } from "@tauri-apps/api/core";

/** A kind of session the user can open: a command typed into a login shell. */
export interface Profile {
  id: string;
  name: string;
  /** Empty means a plain shell. */
  command: string;
}

export interface SettingsData {
  profiles: Profile[];
  /** Profile opened when the app starts; null opens nothing. */
  startup: string | null;
}

export const newId = () => Math.random().toString(36).slice(2, 10);

export const DEFAULTS: SettingsData = {
  profiles: [
    { id: "claude", name: "Claude", command: "claude" },
    { id: "shell", name: "Shell", command: "" },
  ],
  startup: "shell",
};

function normalize(raw: unknown): SettingsData {
  const data = (raw ?? {}) as Partial<SettingsData>;
  const profiles = Array.isArray(data.profiles)
    ? data.profiles
        .filter((p) => p && typeof p.name === "string" && typeof p.command === "string")
        .map((p) => ({ id: typeof p.id === "string" ? p.id : newId(), name: p.name, command: p.command }))
    : structuredClone(DEFAULTS.profiles);
  const startup = profiles.some((p) => p.id === data.startup) ? data.startup! : null;
  return { profiles, startup: data.startup === undefined ? DEFAULTS.startup : startup };
}

/** Settings shared through props; persisted to <app config>/settings.json. */
export class Settings {
  profiles = $state<Profile[]>(structuredClone(DEFAULTS.profiles));
  startup = $state<string | null>(DEFAULTS.startup);
  error = $state<string | null>(null);

  async load() {
    try {
      this.apply(normalize(await invoke<unknown>("load_settings")));
    } catch (e) {
      // Keep defaults but don't overwrite a file we couldn't read.
      this.error = `Settings file could not be read, using defaults: ${e}`;
    }
  }

  async save(data: SettingsData) {
    const next = normalize(data);
    await invoke("save_settings", { value: next });
    this.apply(next);
    this.error = null;
  }

  profile(id: string | null) {
    return this.profiles.find((p) => p.id === id) ?? null;
  }

  private apply(data: SettingsData) {
    this.profiles = data.profiles;
    this.startup = data.startup;
  }
}

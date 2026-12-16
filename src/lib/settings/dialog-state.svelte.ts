/**
 * The Settings dialog's state: a draft of the settings (nothing is saved
 * until Save), the shown section and profile, and what the dialog reads from
 * the host on demand (Claude login, AWS profiles, sbx and its network rules).
 * The section components only lay it out.
 */
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { LOGIN_AGENT } from "../agents";
import {
  agentLoginRemove,
  agentLoginSet,
  agentLoginStatus,
  awsProfiles,
  sandboxPolicy,
  sandboxPolicyRemove,
  sandboxPolicySet,
  sandboxStatus,
} from "../ipc";
import { awsDefaultOf, MAX_AWS_PROFILES } from "../aws-profiles";
import { DEFAULT_PROVIDER, PROVIDERS } from "../sandbox-providers";
import { rebaseDraft } from "./rebase";
import { newId, validHost, validMountPath, type Profile, type Settings, type SettingsData } from "../settings.svelte";

export type Section = "general" | "sessions" | "sandbox" | "appearance" | "shortcuts";

export const SECTIONS: { id: Section; label: string }[] = [
  { id: "general", label: "General" },
  { id: "sessions", label: "Sessions" },
  { id: "sandbox", label: "Sandbox" },
  { id: "appearance", label: "Appearance" },
  { id: "shortcuts", label: "Shortcuts" },
];

export const SETUP_STEPS = [
  { id: "install", title: "Install sbx" },
  { id: "login", title: "Sign in to Docker" },
  { id: "policy", title: "Choose the Balanced network policy" },
] as const;

/** `sbx version v0.56.0 2b95… (build …)` → `v0.56.0`. */
export const sbxShortVersion = (v: string | null) => v?.match(/v\d+\.\d+\.\d+\S*/)?.[0] ?? "installed";

export const deps = {
  openDialog,
  agentLoginRemove,
  agentLoginSet,
  agentLoginStatus,
  awsProfiles,
  sandboxPolicy,
  sandboxPolicyRemove,
  sandboxPolicySet,
  sandboxStatus,
};

export class SettingsDialogState {
  /** Edited on a copy taken on open; nothing is saved until Save. */
  draft = $state<SettingsData>(null!);
  section = $state<Section>("general");
  /** The profile whose page is shown under Sessions. */
  selectedId = $state<string | null>(null);
  current = $derived(this.draft.profiles.find((p) => p.id === this.selectedId) ?? this.draft.profiles[0]);
  /** A host or folder the per-profile sandbox lists refused. */
  hostError = $state<string | null>(null);
  error = $state<string | null>(null);
  saving = $state(false);
  invalid = $derived(this.draft.profiles.some((p) => !p.name.trim()));

  /** Whether a Claude subscription login for sandboxes is stored. */
  claudeLogin = $state<boolean | undefined>(undefined);
  loginToken = $state("");
  loginMessage = $state<string | null>(null);
  /** The host's AWS profiles; null when there are none (no CLI). */
  awsList = $state<string[] | null | undefined>(undefined);

  // Sandbox: what's installed, whether it's set up, and sbx's global rules.
  // The page is the default provider's (Docker Sandboxes, the only one so far).
  readonly provider = PROVIDERS[DEFAULT_PROVIDER];
  sbx = $state<{ sbx: string | null; sbxVersion: string | null } | undefined>(undefined);
  policy = $state<string | null>(null);
  /** Why reading the rules failed (sbx's error), if it did. */
  policyError = $state<string | null>(null);
  policyHost = $state("");
  policyBusy = $state(false);
  policyMessage = $state<string | null>(null);
  /** The rules laid out, when sbx gave JSON (an older sbx gives a table: shown as is). */
  rules = $derived(this.policy === null ? null : this.provider.parseRules(this.policy));

  /** The first setup step left, "ready" when there's none. */
  sbxSetup = $derived.by(() => {
    if (this.sbx === undefined) return "checking";
    if (!this.sbx.sbx) return "install";
    if (this.policy === null && this.policyError === null) return "checking";
    if (this.policyError !== null && this.provider.needsSignIn(this.policyError)) return "login";
    if (this.policyError !== null && /network policy has not been initialized/i.test(this.policyError)) return "policy";
    return "ready";
  });
  /** An sbx error the steps don't explain (e.g. its service isn't answering). */
  sbxProblem = $derived(
    this.sbxSetup === "ready" && this.policyError ? this.provider.explainError(this.policyError) : null,
  );

  /** The saved settings the draft started from (or was last rebased on). */
  private base: SettingsData;

  constructor(
    readonly settings: Settings,
    initial: Section = "general",
    private d = deps,
  ) {
    this.base = settings.snapshot();
    this.draft = settings.snapshot();
    this.section = initial;
  }

  /** The saved settings changed while the dialog is open: keep the user's edits, take the rest. */
  rebase(theirs: SettingsData) {
    if (JSON.stringify(theirs) === JSON.stringify(this.base)) return;
    this.draft = rebaseDraft(this.base, $state.snapshot(this.draft), theirs);
    this.base = theirs;
  }

  /** Reads what the shown section needs from the host, once. */
  loadForSection() {
    const s = this.section;
    if ((s === "sandbox" || s === "sessions") && this.claudeLogin === undefined) {
      if (!LOGIN_AGENT) this.claudeLogin = false;
      else
        this.d.agentLoginStatus(LOGIN_AGENT).then(
          (v) => (this.claudeLogin = v),
          () => (this.claudeLogin = false),
        );
    }
    if (s === "sessions" && this.awsList === undefined) {
      this.d.awsProfiles().then(
        (l) => (this.awsList = l.length ? l : null),
        () => (this.awsList = null),
      );
    }
    if ((s === "sandbox" || s === "sessions") && this.sbx === undefined) this.checkSbx();
  }

  // ---- Profiles ----

  addProfile() {
    this.selectedId = null;
    queueMicrotask(() => (this.selectedId = this.draft.profiles.at(-1)?.id ?? null));
    this.draft.profiles.push({
      id: newId(),
      name: "",
      command: "",
      resume: "",
      enabled: true,
      mcp: false,
      sandbox: "host",
      sandboxAllow: [],
      sandboxDeny: [],
      awsProfiles: [],
      awsDefault: "",
      sandboxMounts: [],
    });
  }

  removeProfile(i: number) {
    const [p] = this.draft.profiles.splice(i, 1);
    if (this.draft.startup === p.id) this.draft.startup = null;
  }

  move(i: number, dir: number) {
    const j = i + dir;
    const list = this.draft.profiles;
    if (j < 0 || j >= list.length) return;
    [list[i], list[j]] = [list[j], list[i]];
  }

  /** A disabled profile can't open on start. */
  dropDisabledStartup() {
    const d = this.draft;
    if (d.startup && !d.profiles.some((p) => p.id === d.startup && p.enabled)) d.startup = null;
  }

  /** Adds a folder (read-only) to a sandboxed profile, picked in the system dialog. */
  async addFolder(p: Profile) {
    const picked = await this.d.openDialog({ directory: true, title: "A folder for the sandbox" });
    if (typeof picked !== "string") return;
    if (!validMountPath(picked)) return void (this.hostError = `Docker Sandboxes can't take this path: ${picked}`);
    this.hostError = null;
    if (!p.sandboxMounts.some((m) => m.path === picked)) p.sandboxMounts.push({ path: picked, write: false });
  }

  /** Adds a host to a profile's allowed or blocked list; false if it isn't one. */
  addHost(hosts: string[], host: string) {
    if (!validHost(host)) {
      this.hostError = `Not a host name or address: ${host}`;
      return false;
    }
    if (!hosts.includes(host)) hosts.push(host);
    this.hostError = null;
    return true;
  }

  // ---- AWS profiles of a sandboxed profile ----

  /** Adds the first host profile the list doesn't have yet (its region still to set). */
  addAws(p: Profile) {
    const free = (this.awsList ?? []).find((n) => !p.awsProfiles.some((a) => a.profile === n));
    if (!free || p.awsProfiles.length >= MAX_AWS_PROFILES) return;
    const region = p.awsProfiles.find((a) => a.region)?.region ?? "";
    p.awsProfiles.push({ profile: free, region });
  }

  /** Points row `i` at another host profile; the default follows it. */
  renameAws(p: Profile, i: number, name: string) {
    const row = p.awsProfiles[i];
    if (!row || p.awsProfiles.some((a, j) => j !== i && a.profile === name)) return;
    if (awsDefaultOf(p.awsProfiles, p.awsDefault) === row.profile) p.awsDefault = name;
    row.profile = name;
  }

  removeAws(p: Profile, i: number) {
    const [gone] = p.awsProfiles.splice(i, 1);
    if (gone && p.awsDefault === gone.profile) p.awsDefault = "";
  }

  // ---- Claude login for sandboxes (stored right away, outside Save) ----

  async storeClaudeLogin() {
    try {
      await this.d.agentLoginSet(LOGIN_AGENT!, this.loginToken.trim());
      this.claudeLogin = true;
      this.loginToken = "";
      this.loginMessage = null;
    } catch (e) {
      this.loginMessage = String(e);
    }
  }

  async removeClaudeLogin() {
    try {
      await this.d.agentLoginRemove(LOGIN_AGENT!);
      this.claudeLogin = false;
    } catch (e) {
      this.loginMessage = String(e);
    }
  }

  // ---- sbx ----

  checkSbx() {
    this.d.sandboxStatus(this.provider.id).then(
      (s) => {
        this.sbx = s;
        if (s.sbx) this.loadPolicy();
      },
      () => (this.sbx = { sbx: null, sbxVersion: null }),
    );
  }

  /** Forgets what was found; `loadForSection` asks again. */
  recheckSbx() {
    this.sbx = undefined;
    this.policy = this.policyError = null;
  }

  loadPolicy() {
    this.d.sandboxPolicy(this.provider.id).then(
      (p) => {
        this.policy = p || "(no rules)";
        this.policyError = null;
      },
      (e) => {
        this.policy = null;
        this.policyError = String(e);
      },
    );
  }

  /** Allow or block the typed host, or drop a rule (its ×), through `sbx policy`. */
  async changePolicy(action: "allow" | "deny" | "remove", host = this.policyHost.trim()) {
    if (!validHost(host)) return void (this.policyMessage = `Not a host name or address: ${host || "(empty)"}`);
    this.policyBusy = true;
    try {
      const out =
        action === "remove"
          ? await this.d.sandboxPolicyRemove(this.provider.id, host)
          : await this.d.sandboxPolicySet(this.provider.id, action === "allow", host);
      this.policyMessage = out || "Done.";
      if (action !== "remove") this.policyHost = "";
      this.loadPolicy();
    } catch (e) {
      this.policyMessage = this.provider.explainError(e);
    } finally {
      this.policyBusy = false;
    }
  }

  // ---- Save ----

  /** Saves the draft (names and commands trimmed); true if it was saved. */
  async save() {
    this.saving = true;
    try {
      await this.settings.save({
        ...this.draft,
        profiles: this.draft.profiles.map((p) => ({
          ...p,
          name: p.name.trim(),
          command: p.command.trim(),
          resume: p.resume.trim(),
        })),
      });
      return true;
    } catch (e) {
      this.error = String(e);
      return false;
    } finally {
      this.saving = false;
    }
  }
}

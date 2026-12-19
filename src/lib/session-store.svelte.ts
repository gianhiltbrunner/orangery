import { resumesTab, validAgentField } from "./agents";
import { DEFAULT_PROVIDER, providerOf } from "./sandbox-providers";
import { savedAwsRun } from "./aws-profiles";
import { validHost, validMountPath, type SandboxRun } from "./settings.svelte";

export type Status = "busy" | "idle" | "attention" | "exited";

/** What a tab runs: a snapshot of its profile when it was opened. */
import type { SessionProfile } from "./settings.svelte";
export type { SessionProfile };

export interface Session {
  key: number;
  /** Snapshot, so editing profiles never changes an open tab. */
  profile: SessionProfile;
  /** Absolute folder the session runs in; null means the home folder. */
  folder: string | null;
  /** Set by the user; wins over the terminal title. */
  name: string;
  title: string;
  /**
   * The last real title (without spinner glyphs), saved with the tab, so a
   * restored tab that hasn't started yet still shows what it was about.
   */
  lastTitle: string;
  status: Status;
  /** "agent" once the program reported progress itself; then output timing is ignored. */
  source: "activity" | "agent";
  /** Last notification text from the agent. */
  message: string;
  lastOutput: number;
  busySince: number;
  /** Start of the current output burst; null after a quiet spell. */
  burstStart: number | null;
  /** The process runs only once started; restored tabs start when first shown. */
  started: boolean;
  /** Start with the profile's resume command instead of its command. */
  resume: boolean;
  /**
   * Stable across restarts and given to the shell as `$ORANGERY_TAB_ID`, so a
   * profile can tie the tab to one conversation (see agents.ts).
   */
  tabId: string;
  /**
   * The conversation an earlier version saved for this tab. The app now
   * keeps it in a file of its own (written by the agent's hook), which this
   * only seeds when there is none yet; kept until then.
   */
  legacyConversation?: string;
  /** Its sandbox's name when that isn't `sandboxName(tabId)`: a tab from before the rename. */
  sandboxName?: string;
  /** Hosts the user let this tab's sandbox reach on its agent's request, beyond its profile's. */
  allowedHosts: string[];
}

export interface SavedSession {
  profile: SessionProfile;
  folder: string | null;
  name: string;
  /** The last terminal title (see `Session.lastTitle`). */
  title?: string;
  /** Missing in files from before tab ids: such tabs resume the old way. */
  tabId?: string;
  /** Saved by earlier versions (see `Session.legacyConversation`). */
  claudeSession?: string;
  /** A sandboxed tab's sandbox. Missing in files from before the rename: `pitwall-<tab id>`. */
  sandboxName?: string;
  /** See `Session.allowedHosts`; the rules live on in the tab's sandbox. */
  allowedHosts?: string[];
}

export interface SavedState {
  version: 1;
  root: string | null;
  recents: string[];
  sessions: SavedSession[];
  /** Index of the active tab within each folder's tabs, keyed by folder ("" = home). */
  active: Record<string, number>;
  /** The file shown in the preview, reopened with the folder. */
  file?: string | null;
}

/** Output quieter than this counts as idle. */
export const IDLE_MS = 1500;
/** Output must keep coming this long before a session shows as busy, so idle redraws don't. */
export const BUSY_MS = 1000;
/** Only output bursts longer than this count as work worth flagging. */
export const WORK_MS = 3000;
/** Minimum gap between two notifications from the same session. */
export const NOTIFY_GAP_MS = 5000;
const MAX_RECENTS = 8;

export const folderKey = (folder: string | null) => folder ?? "";

/** A terminal title without the spinner glyphs agents put in front of it. */
export const cleanTitle = (title: string) => title.replace(/^[^\p{L}\p{N}]+\s*/u, "").trim();

/** Saved titles are only shown, never run: still, keep them short and printable. */
const MAX_TITLE = 200;
const savedTitle = (title: string) =>
  // eslint-disable-next-line no-control-regex -- dropping control characters is the point
  title.replace(/[\x00-\x1f\x7f-\x9f]/g, "").slice(0, MAX_TITLE);

/**
 * Tab label: the user's name, else the program's title (minus spinner
 * glyphs), else the title it had last time (a restored tab), else the profile.
 */
export const sessionLabel = (s: Session) => s.name || cleanTitle(s.title) || s.lastTitle || s.profile.name;

/** All sessions across folders. The tab bar shows the current folder's. */
export class SessionStore {
  list = $state<Session[]>([]);
  activeByFolder = $state<Record<string, number>>({});
  recents = $state<string[]>([]);
  current = $state<string | null>(null);
  windowFocused = $state(true);

  /** Called when a session needs the user and they can't see it. */
  onattention: (s: Session, message: string) => void = () => {};

  private nextKey = 1;
  private lastNotified = new Map<number, number>();

  visible = $derived(this.list.filter((s) => s.folder === this.current));
  active = $derived(this.activeByFolder[folderKey(this.current)] ?? null);

  find(key: number) {
    return this.list.find((s) => s.key === key);
  }

  /** Whether the user can see this session right now. */
  seen(s: Session) {
    return this.windowFocused && s.folder === this.current && this.active === s.key;
  }

  /** `profile`: a tab's copy (`sessionProfile`); a sandbox spec comes along, a profile's `sandbox` setting doesn't. */
  add(
    profile: Omit<SessionProfile, "sandbox"> & { sandbox?: SessionProfile["sandbox"] | string },
    folder: string | null,
    opts: Partial<Session> = {},
  ) {
    const sandbox = typeof profile.sandbox === "object" ? { ...profile.sandbox } : undefined;
    const s: Session = {
      key: this.nextKey++,
      profile: {
        ...(profile.id && { id: profile.id }),
        name: profile.name,
        command: profile.command,
        resume: profile.resume,
        ...(profile.agent && { agent: profile.agent }),
        ...(sandbox && { sandbox }),
        ...(profile.plain && { plain: { ...profile.plain } }),
      },
      folder,
      name: "",
      title: "",
      lastTitle: "",
      status: "idle",
      source: "activity",
      message: "",
      lastOutput: 0,
      busySince: 0,
      burstStart: null,
      started: true,
      resume: false,
      tabId: crypto.randomUUID(),
      allowedHosts: [],
      ...opts,
    };
    this.list.push(s);
    if (s.started) this.activate(s.key);
    else this.activeByFolder[folderKey(folder)] ??= s.key;
    return this.find(s.key)!;
  }

  remove(key: number) {
    const s = this.find(key);
    if (!s) return;
    const k = folderKey(s.folder);
    const siblings = this.list.filter((x) => x.folder === s.folder);
    const i = siblings.findIndex((x) => x.key === key);
    this.list = this.list.filter((x) => x.key !== key);
    this.lastNotified.delete(key);
    if (this.activeByFolder[k] === key) {
      const rest = siblings.filter((x) => x.key !== key);
      const next = rest[Math.min(i, rest.length - 1)];
      if (next) this.activate(next.key);
      else delete this.activeByFolder[k];
    }
  }

  activate(key: number) {
    const s = this.find(key);
    if (!s) return;
    this.activeByFolder[folderKey(s.folder)] = key;
    if (s.folder === this.current) {
      s.started = true;
      this.acknowledge(s);
    }
  }

  /** Switches the visible folder; returns whether it has any sessions. */
  setCurrent(folder: string | null) {
    this.current = folder;
    if (folder) this.recents = [folder, ...this.recents.filter((f) => f !== folder)].slice(0, MAX_RECENTS);
    const a = this.active;
    if (a !== null) this.activate(a);
    return this.visible.length > 0;
  }

  setWindowFocused(focused: boolean) {
    this.windowFocused = focused;
    const a = this.active === null ? undefined : this.find(this.active);
    if (focused && a) this.acknowledge(a);
  }

  /** Moves a tab to `index` among the current folder's tabs. */
  move(key: number, index: number) {
    const order = this.visible.map((s) => s.key).filter((k) => k !== key);
    if (order.length === this.visible.length) return;
    order.splice(Math.max(0, Math.min(index, order.length)), 0, key);
    const byKey = new Map(this.list.map((s) => [s.key, s]));
    let slot = 0;
    this.list = this.list.map((s) => (s.folder === this.current ? byKey.get(order[slot++])! : s));
  }

  /**
   * The program set its terminal title. Only a changed real title updates
   * `lastTitle`, so a spinner animating in front of it doesn't trigger saves.
   */
  title(key: number, title: string) {
    const s = this.find(key);
    if (!s) return;
    s.title = title;
    const clean = savedTitle(cleanTitle(title));
    if (clean && clean !== s.lastTitle) s.lastTitle = clean;
  }

  output(key: number, now: number) {
    const s = this.find(key);
    if (!s || s.status === "exited") return;
    if (s.burstStart === null || now - s.lastOutput > IDLE_MS) s.burstStart = now;
    s.lastOutput = now;
    if (s.source === "activity" && s.status !== "busy" && now - s.burstStart >= BUSY_MS) {
      s.status = "busy";
      s.busySince = s.burstStart;
    }
  }

  /** Progress reported by the program itself (OSC 9;4). */
  progress(key: number, busy: boolean, now: number) {
    const s = this.find(key);
    if (!s || s.status === "exited") return;
    s.source = "agent";
    if (busy) {
      if (s.status !== "busy") s.busySince = now;
      s.status = "busy";
    } else if (s.status === "busy") {
      this.flag(s, "Finished", now);
    }
  }

  /** A notification or bell from the program. */
  notify(key: number, message: string, now: number) {
    const s = this.find(key);
    if (!s || s.status === "exited") return;
    if (message) s.message = message;
    this.flag(s, message || "Needs your attention", now);
  }

  exited(key: number) {
    const s = this.find(key);
    if (s) s.status = "exited";
  }

  /** Output-timing fallback for programs that report nothing. */
  tick(now: number) {
    for (const s of this.list) {
      if (s.source !== "activity" || s.status !== "busy" || now - s.lastOutput <= IDLE_MS) continue;
      if (s.lastOutput - s.busySince >= WORK_MS) this.flag(s, "Finished or waiting for input", now);
      else s.status = "idle";
    }
  }

  private flag(s: Session, message: string, now: number) {
    if (this.seen(s)) {
      s.status = "idle";
      return;
    }
    s.status = "attention";
    const last = this.lastNotified.get(s.key) ?? -Infinity;
    if (now - last >= NOTIFY_GAP_MS) {
      this.lastNotified.set(s.key, now);
      this.onattention(s, message);
    }
  }

  private acknowledge(s: Session) {
    if (s.status === "attention" && this.windowFocused) {
      s.status = "idle";
      s.message = "";
    }
  }

  attentionCount() {
    return this.list.filter((s) => s.status === "attention").length;
  }

  serialize(): SavedState {
    const active: Record<string, number> = {};
    for (const [k, key] of Object.entries(this.activeByFolder)) {
      const i = this.list.filter((s) => folderKey(s.folder) === k).findIndex((s) => s.key === key);
      if (i >= 0) active[k] = i;
    }
    return {
      version: 1,
      root: this.current,
      recents: [...this.recents],
      sessions: this.list.map((s) => ({
        profile: { ...s.profile },
        folder: s.folder,
        name: s.name,
        ...(s.lastTitle && { title: s.lastTitle }),
        tabId: s.tabId,
        ...(s.legacyConversation && { claudeSession: s.legacyConversation }),
        ...(s.profile.sandbox && { sandboxName: sandboxOf(s) }),
        ...(s.allowedHosts.length && { allowedHosts: [...s.allowedHosts] }),
      })),
      active,
    };
  }

  /**
   * Recreates saved tabs without starting them. A resume command that names
   * the tab (`$ORANGERY_TAB_ID`), or a tab's own sandbox, resumes every tab,
   * each its own conversation.
   * Others usually pick up the folder's latest conversation, which two tabs
   * would share, so only the first tab per folder and profile resumes.
   */
  restore(state: SavedState) {
    this.recents = state.recents.filter((r) => typeof r === "string").slice(0, MAX_RECENTS);
    const resumed = new Set<string>();
    for (const saved of state.sessions) {
      const id = `${folderKey(saved.folder)}\0${saved.profile.command}`;
      // A sandboxed tab has a sandbox of its own: "continue" is its own conversation.
      const exact = usesTabId(saved.profile.resume) || !!saved.profile.sandbox;
      const resume = !!saved.profile.resume && (exact || !resumed.has(id));
      if (resume && !exact) resumed.add(id);
      const opts: Partial<Session> = { name: saved.name, started: false, resume };
      if (saved.title) opts.lastTitle = saved.title;
      if (saved.tabId) opts.tabId = saved.tabId;
      if (saved.claudeSession) opts.legacyConversation = saved.claudeSession;
      if (saved.sandboxName && saved.tabId && saved.sandboxName !== sandboxName(saved.tabId))
        opts.sandboxName = saved.sandboxName;
      if (saved.allowedHosts?.length) opts.allowedHosts = [...saved.allowedHosts];
      this.add(saved.profile, saved.folder, opts);
    }
    for (const [k, i] of Object.entries(state.active)) {
      const s = this.list.filter((x) => folderKey(x.folder) === k)[i];
      if (s) this.activeByFolder[k] = s.key;
    }
  }
}

/** Whether a resume command reopens the tab's own conversation (see `resumesTab`). */
export const usesTabId = resumesTab;

/** Profile ids: `newId()`'s or `orangery profile add`'s (a slug of the name). */
const PROFILE_ID = /^[a-z0-9][a-z0-9-]{0,63}$/;

const TAB_ID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

/** The Docker Sandbox of a tab: one per tab, so resuming continues its own conversation. */
export const sandboxName = (tabId: string) => `orangery-${tabId.toLowerCase()}`;
/** A tab's sandbox: its own name if it has one from before the rename, else `sandboxName`. */
export const sandboxOf = (s: { tabId: string; sandboxName?: string }) => s.sandboxName ?? sandboxName(s.tabId);
const SANDBOX_NAME = /^(orangery|pitwall)-[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;

/**
 * A saved tab's sandbox spec, if well-formed (it becomes the provider's
 * arguments). Specs without a provider are the default provider's.
 */
function validSandbox(v: unknown): v is SandboxRun {
  const r = v as SandboxRun;
  const strings = (a: unknown) => Array.isArray(a) && a.every((x) => typeof x === "string");
  const provider = !!r && typeof r === "object" ? providerOf(r.provider) : null;
  return (
    !!provider &&
    [...provider.agents, ""].includes(r.agent) &&
    strings(r.args) &&
    strings(r.resumeArgs) &&
    (r.allow === undefined || (strings(r.allow) && r.allow.every(validHost))) &&
    (r.deny === undefined || (strings(r.deny) && r.deny.every(validHost))) &&
    (r.inject === undefined || typeof r.inject === "boolean") &&
    (r.mcp === undefined || typeof r.mcp === "boolean") &&
    (r.mounts === undefined ||
      (Array.isArray(r.mounts) &&
        r.mounts.every(
          (m) => !!m && typeof m.path === "string" && validMountPath(m.path) && typeof m.write === "boolean",
        ))) &&
    savedAwsRun(r.aws) !== undefined &&
    (r.error === undefined || typeof r.error === "string")
  );
}

/** Validates a saved-sessions file, dropping anything malformed. */
export function parseSaved(raw: unknown): SavedState | null {
  if (!raw || typeof raw !== "object") return null;
  const d = raw as Partial<SavedState>;
  const str = (v: unknown) => (typeof v === "string" ? v : "");
  const sessions = (Array.isArray(d.sessions) ? d.sessions : [])
    .filter((s) => s && s.profile && typeof s.profile.command === "string")
    .map((s) => ({
      profile: {
        ...(typeof s.profile.id === "string" && PROFILE_ID.test(s.profile.id) && { id: s.profile.id }),
        name: str(s.profile.name) || "Session",
        command: s.profile.command,
        resume: str(s.profile.resume),
        ...(validAgentField(s.profile.agent) && { agent: s.profile.agent }),
        ...(s.profile.plain &&
          typeof s.profile.plain === "object" && {
            plain: { command: str(s.profile.plain.command), resume: str(s.profile.plain.resume) },
          }),
        ...(validSandbox(s.profile.sandbox) && {
          sandbox: {
            ...s.profile.sandbox,
            provider: s.profile.sandbox.provider ?? DEFAULT_PROVIDER,
            // Tabs saved before several AWS profiles had one: a list of one.
            aws: savedAwsRun(s.profile.sandbox.aws),
          },
        }),
      },
      folder: typeof s.folder === "string" ? s.folder : null,
      name: str(s.name),
      ...(savedTitle(str(s.title)) && { title: savedTitle(str(s.title)) }),
      // Only UUIDs: the id ends up in the shell's environment.
      ...(typeof s.tabId === "string" && TAB_ID.test(s.tabId) ? { tabId: s.tabId.toLowerCase() } : {}),
      // Also a UUID only: it's typed into the shell's environment too.
      ...(typeof s.claudeSession === "string" && TAB_ID.test(s.claudeSession)
        ? { claudeSession: s.claudeSession.toLowerCase() }
        : {}),
      // Sandboxed tabs saved before the rename have no name: theirs is `pitwall-<tab id>`.
      ...(typeof s.sandboxName === "string" && SANDBOX_NAME.test(s.sandboxName)
        ? { sandboxName: s.sandboxName }
        : validSandbox(s.profile.sandbox) && typeof s.tabId === "string" && TAB_ID.test(s.tabId)
          ? { sandboxName: `pitwall-${s.tabId.toLowerCase()}` }
          : {}),
      ...(Array.isArray(s.allowedHosts) &&
        validSandbox(s.profile.sandbox) && {
          allowedHosts: [...new Set(s.allowedHosts.filter((h) => typeof h === "string" && validHost(h)))],
        }),
    }));
  const active: Record<string, number> = {};
  for (const [k, v] of Object.entries(d.active ?? {})) if (Number.isInteger(v)) active[k] = v as number;
  return {
    version: 1,
    root: typeof d.root === "string" ? d.root : null,
    recents: Array.isArray(d.recents) ? d.recents.filter((r) => typeof r === "string") : [],
    sessions,
    active,
    ...(typeof d.file === "string" && { file: d.file }),
  };
}

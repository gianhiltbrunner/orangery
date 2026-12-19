import { beforeEach, describe, expect, it } from "vitest";
import {
  BUSY_MS,
  folderKey,
  IDLE_MS,
  NOTIFY_GAP_MS,
  parseSaved,
  sandboxOf,
  usesTabId,
  type SavedSession,
  type SavedState,
  sessionLabel,
  SessionStore,
  WORK_MS,
} from "./session-store.svelte";

const claude = { name: "Claude", command: "claude", resume: "claude --continue", enabled: true };
const shell = { name: "Shell", command: "", resume: "", enabled: true };

describe("SessionStore", () => {
  let store: SessionStore;
  let alerts: string[];

  beforeEach(() => {
    store = new SessionStore();
    alerts = [];
    store.onattention = (s, msg) => alerts.push(`${s.profile.name}: ${msg}`);
    store.setCurrent("/a");
  });

  /** Steady output from `from` to `to`, like a working agent. */
  const stream = (key: number, from: number, to: number) => {
    for (let t = from; t < to; t += 100) store.output(key, t);
    store.output(key, to);
  };

  it("keeps tabs per folder", () => {
    const a = store.add(claude, "/a");
    store.setCurrent("/b");
    const b = store.add(shell, "/b");
    expect(store.visible.map((s) => s.key)).toEqual([b.key]);
    store.setCurrent("/a");
    expect(store.visible.map((s) => s.key)).toEqual([a.key]);
    expect(store.active).toBe(a.key);
  });

  it("reorders only the current folder's tabs", () => {
    const a1 = store.add(claude, "/a");
    store.add(shell, "/b");
    const a2 = store.add(shell, "/a");
    const a3 = store.add(shell, "/a");
    store.move(a3.key, 0);
    expect(store.visible.map((s) => s.key)).toEqual([a3.key, a1.key, a2.key]);
    expect(store.list[1].folder).toBe("/b");
  });

  it("activates a neighbour when the active tab closes", () => {
    const a = store.add(claude, "/a");
    const b = store.add(shell, "/a");
    store.remove(b.key);
    expect(store.active).toBe(a.key);
    store.remove(a.key);
    expect(store.active).toBeNull();
  });

  it("flags background agents that go quiet after real work", () => {
    const bg = store.add(claude, "/a");
    store.add(shell, "/a"); // now the active one
    stream(bg.key, 0, WORK_MS);
    expect(bg.status).toBe("busy");
    store.tick(WORK_MS + IDLE_MS + 1);
    expect(bg.status).toBe("attention");
    expect(alerts).toEqual(["Claude: Finished or waiting for input"]);
  });

  it("does not flag short bursts or sessions the user is watching", () => {
    const s = store.add(claude, "/a");
    stream(s.key, 0, WORK_MS);
    store.tick(WORK_MS + IDLE_MS + 1);
    expect(s.status).toBe("idle");
    const bg = store.add(shell, "/a");
    store.activate(s.key);
    store.output(bg.key, 0);
    store.tick(IDLE_MS + 1);
    expect(bg.status).toBe("idle");
    expect(alerts).toEqual([]);
  });

  it("notifies when the window is in the background even for the active tab", () => {
    const s = store.add(claude, "/a");
    store.setWindowFocused(false);
    store.notify(s.key, "Claude needs your permission", 0);
    expect(s.status).toBe("attention");
    expect(alerts).toEqual(["Claude: Claude needs your permission"]);
    store.setWindowFocused(true);
    expect(s.status).toBe("idle");
  });

  it("trusts reported progress over output timing and throttles alerts", () => {
    const bg = store.add(claude, "/b");
    store.progress(bg.key, true, 0);
    store.output(bg.key, 10);
    store.tick(10_000);
    expect(bg.status).toBe("busy");
    store.progress(bg.key, false, 10_000);
    expect(bg.status).toBe("attention");
    store.notify(bg.key, "", 11_000);
    expect(alerts).toEqual(["Claude: Finished"]);
  });

  it("round-trips through the saved file, resuming once per folder and profile", () => {
    const a = store.add(claude, "/a");
    a.name = "refactor";
    store.add(claude, "/a");
    store.add(claude, "/b");
    store.add(shell, null);
    store.activate(a.key);
    const saved = parseSaved(JSON.parse(JSON.stringify(store.serialize())))!;

    const next = new SessionStore();
    next.restore(saved);
    expect(next.list.map((s) => [s.folder, s.name, s.resume, s.started])).toEqual([
      ["/a", "refactor", true, false],
      ["/a", "", false, false],
      ["/b", "", true, false],
      [null, "", false, false],
    ]);
    next.setCurrent("/a");
    expect(next.active).toBe(next.list[0].key);
    expect(next.list[0].started).toBe(true);
    expect(next.list[1].started).toBe(false);
  });

  it("keeps the agent a tab's profile named, if it's a known one", () => {
    const store = new SessionStore();
    store.add({ name: "Mine", command: "my-claude", resume: "", agent: "claude" }, "/a");
    const saved = parseSaved(JSON.parse(JSON.stringify(store.serialize())))!;
    expect(saved.sessions[0].profile.agent).toBe("claude");
    const odd = parseSaved({ sessions: [{ profile: { name: "x", command: "x", agent: "rm" } }] })!;
    expect(odd.sessions[0].profile.agent).toBeUndefined();
  });

  it("keeps the sandbox of a tab saved before the rename, and names new ones orangery-", () => {
    const tabId = "0c07269b-e130-4f68-a77d-5d7e022b324f";
    const run = { provider: "sbx" as const, agent: "claude", args: [], resumeArgs: ["--continue"] };
    const old = parseSaved({
      sessions: [{ profile: { name: "Claude", command: "", resume: "", sandbox: run }, folder: "/a", name: "", tabId }],
      active: {},
    })!;
    expect(old.sessions[0].sandboxName).toBe(`pitwall-${tabId}`);
    const next = new SessionStore();
    next.restore(old);
    expect(sandboxOf(next.list[0])).toBe(`pitwall-${tabId}`);
    // Saved again and restored: still that sandbox.
    const again = new SessionStore();
    again.restore(parseSaved(JSON.parse(JSON.stringify(next.serialize())))!);
    expect(sandboxOf(again.list[0])).toBe(`pitwall-${tabId}`);
    // A new sandboxed tab: the new name, saved as such.
    const fresh = again.add({ name: "Claude", command: "", resume: "", sandbox: run }, "/a");
    expect(sandboxOf(fresh)).toBe(`orangery-${fresh.tabId}`);
    expect(again.serialize().sessions[1].sandboxName).toBe(`orangery-${fresh.tabId}`);
    // Only names Orangery gives are kept; tabs without a sandbox get none.
    const odd = parseSaved({
      sessions: [
        {
          profile: { name: "S", command: "", resume: "", sandbox: run },
          folder: null,
          name: "",
          tabId,
          sandboxName: "--rm",
        },
      ],
      active: {},
    })!;
    expect(odd.sessions[0].sandboxName).toBe(`pitwall-${tabId}`);
    const plain = parseSaved({
      sessions: [{ profile: { name: "S", command: "", resume: "" }, folder: null, name: "", tabId }],
      active: {},
    })!;
    expect(plain.sessions[0].sandboxName).toBeUndefined();
  });

  it("rejects malformed saved files", () => {
    expect(parseSaved("nope")).toBeNull();
    expect(parseSaved({ sessions: [], file: "/w/a.md" })!.file).toBe("/w/a.md");
    expect(parseSaved({ sessions: [], file: 3 })!.file).toBeUndefined();
    expect(parseSaved(null)).toBeNull();
    expect(parseSaved({ sessions: [{ profile: { name: 1 } }, { profile: { command: "x" } }] })?.sessions).toEqual([
      { profile: { name: "Session", command: "x", resume: "" }, folder: null, name: "" },
    ]);
    expect(
      parseSaved({
        root: 5,
        recents: ["/a", 3, "/b"],
        sessions: "x",
        active: { "/a": 1, "/b": 1.5, "/c": "2" },
      }),
    ).toEqual({ version: 1, root: null, recents: ["/a", "/b"], sessions: [], active: { "/a": 1 } });
    expect(
      parseSaved({ sessions: [null, { profile: { command: "y", resume: 2 }, folder: 7, name: "n" }] })?.sessions,
    ).toEqual([{ profile: { name: "Session", command: "y", resume: "" }, folder: null, name: "n" }]);
  });

  describe("exited sessions", () => {
    it("ignore output, progress and notifications", () => {
      const bg = store.add(claude, "/b");
      store.exited(bg.key);
      store.output(bg.key, 100);
      expect(bg.lastOutput).toBe(0);
      store.progress(bg.key, true, 100);
      expect(bg.source).toBe("activity");
      store.notify(bg.key, "hi", 100);
      expect(bg.status).toBe("exited");
      expect(bg.message).toBe("");
      store.tick(100_000);
      expect(bg.status).toBe("exited");
      expect(alerts).toEqual([]);
    });

    it("ignores unknown keys everywhere", () => {
      store.exited(99);
      store.output(99, 0);
      store.progress(99, true, 0);
      store.notify(99, "x", 0);
      store.remove(99);
      store.activate(99);
      expect(store.list).toEqual([]);
      expect(store.active).toBeNull();
    });
  });

  describe("tick", () => {
    it("leaves agent-reported sessions to the agent", () => {
      const bg = store.add(claude, "/b");
      store.progress(bg.key, true, 0);
      store.output(bg.key, 0);
      store.tick(WORK_MS + IDLE_MS * 10);
      expect(bg.status).toBe("busy");
      expect(alerts).toEqual([]);
    });

    it("keeps a session busy until it has been quiet longer than IDLE_MS", () => {
      const bg = store.add(claude, "/b");
      stream(bg.key, 0, WORK_MS);
      store.tick(WORK_MS + IDLE_MS);
      expect(bg.status).toBe("busy");
      store.tick(WORK_MS + IDLE_MS + 1);
      expect(bg.status).toBe("attention");
    });

    it("drops a short background burst back to idle without alerting", () => {
      const bg = store.add(claude, "/b");
      stream(bg.key, 0, WORK_MS - 1);
      store.tick(WORK_MS + IDLE_MS);
      expect(bg.status).toBe("idle");
      expect(alerts).toEqual([]);
    });

    it("output only marks the start of a busy period once", () => {
      const s = store.add(claude, "/b");
      stream(s.key, 10, 10 + BUSY_MS * 2);
      expect(s.busySince).toBe(10);
      expect(s.lastOutput).toBe(10 + BUSY_MS * 2);
    });

    it("ignores brief redraws from an idle program", () => {
      const s = store.add(claude, "/b");
      store.add(shell, "/b");
      // A redraw every few seconds never adds up to a burst.
      for (let t = 0; t < 30_000; t += IDLE_MS + 1) store.output(s.key, t);
      stream(s.key, 40_000, 40_000 + BUSY_MS - 100);
      expect(s.status).toBe("idle");
      store.output(s.key, 40_000 + BUSY_MS);
      expect(s.status).toBe("busy");
      expect(s.busySince).toBe(40_000);
    });
  });

  describe("progress", () => {
    it("keeps busySince across repeated busy reports and ignores idle reports when not busy", () => {
      const bg = store.add(claude, "/b");
      store.progress(bg.key, true, 5);
      store.progress(bg.key, true, 50);
      expect(bg.busySince).toBe(5);
      store.progress(bg.key, false, 60);
      expect(bg.status).toBe("attention");
      store.progress(bg.key, false, 70_000);
      expect(bg.status).toBe("attention");
      expect(alerts).toEqual(["Claude: Finished"]);
    });

    it("goes idle instead of flagging when the user is watching", () => {
      const s = store.add(claude, "/a");
      store.progress(s.key, true, 0);
      store.progress(s.key, false, 10);
      expect(s.status).toBe("idle");
      expect(alerts).toEqual([]);
    });
  });

  describe("notifications", () => {
    it("throttles per session to one every NOTIFY_GAP_MS", () => {
      const a = store.add(claude, "/b");
      const b = store.add(shell, "/b");
      store.notify(a.key, "one", 1000);
      store.notify(a.key, "two", 1000 + NOTIFY_GAP_MS - 1);
      store.notify(b.key, "other", 1001);
      store.notify(a.key, "three", 1000 + NOTIFY_GAP_MS);
      expect(alerts).toEqual(["Claude: one", "Shell: other", "Claude: three"]);
      // The newest message is kept even when the alert was throttled.
      expect(a.message).toBe("three");
    });

    it("uses a default message for a bell and keeps the previous text", () => {
      const a = store.add(claude, "/b");
      store.notify(a.key, "Question?", 0);
      store.notify(a.key, "", NOTIFY_GAP_MS);
      expect(alerts).toEqual(["Claude: Question?", "Claude: Needs your attention"]);
      expect(a.message).toBe("Question?");
    });

    it("counts sessions needing attention", () => {
      const a = store.add(claude, "/b");
      const b = store.add(shell, "/c");
      store.add(shell, "/d");
      store.notify(a.key, "", 0);
      store.notify(b.key, "", 0);
      expect(store.attentionCount()).toBe(2);
    });
  });

  describe("window focus", () => {
    it("flags the active tab while the window is in the background", () => {
      const s = store.add(claude, "/a");
      expect(store.seen(s)).toBe(true);
      store.setWindowFocused(false);
      expect(store.seen(s)).toBe(false);
      stream(s.key, 0, WORK_MS);
      store.tick(WORK_MS + IDLE_MS + 1);
      expect(s.status).toBe("attention");
      // Activating while unfocused doesn't count as seeing it.
      store.activate(s.key);
      expect(s.status).toBe("attention");
      store.setWindowFocused(true);
      expect(s.status).toBe("idle");
      expect(s.message).toBe("");
    });

    it("only acknowledges the active tab of the current folder on focus", () => {
      const bg = store.add(claude, "/b");
      store.add(shell, "/a");
      store.setWindowFocused(false);
      store.notify(bg.key, "x", 0);
      store.setWindowFocused(true);
      expect(bg.status).toBe("attention");
    });

    it("copes with no active tab", () => {
      store.setWindowFocused(false);
      store.setWindowFocused(true);
      expect(store.windowFocused).toBe(true);
    });
  });

  describe("tabs", () => {
    it("removing the active tab of a background folder activates a sibling without starting it", () => {
      store.setCurrent("/b");
      const b1 = store.add(claude, "/b");
      const b2 = store.add(shell, "/b", { started: false });
      store.activate(b1.key);
      store.setCurrent("/a");
      store.activate(b2.key);
      expect(store.activeByFolder["/b"]).toBe(b2.key);
      expect(b2.started).toBe(false);
      store.remove(b2.key);
      expect(store.activeByFolder["/b"]).toBe(b1.key);
      store.remove(b1.key);
      expect("/b" in store.activeByFolder).toBe(false);
      expect(store.active).toBeNull();
    });

    it("removing an inactive tab keeps the active one", () => {
      const a = store.add(claude, "/a");
      const b = store.add(shell, "/a");
      store.remove(a.key);
      expect(store.active).toBe(b.key);
      expect(store.visible.map((s) => s.key)).toEqual([b.key]);
    });

    it("activates the next tab to the right, else the last one", () => {
      const a = store.add(claude, "/a");
      const b = store.add(shell, "/a");
      const c = store.add(shell, "/a");
      store.activate(b.key);
      store.remove(b.key);
      expect(store.active).toBe(c.key);
      store.remove(c.key);
      expect(store.active).toBe(a.key);
    });

    it("dormant tabs claim the active slot only when the folder has none", () => {
      const a = store.add(claude, "/b", { started: false });
      const b = store.add(claude, "/b", { started: false });
      expect(store.activeByFolder["/b"]).toBe(a.key);
      expect(a.started).toBe(false);
      expect(b.started).toBe(false);
      // Switching to the folder starts its active tab only.
      expect(store.setCurrent("/b")).toBe(true);
      expect(a.started).toBe(true);
      expect(b.started).toBe(false);
    });

    it("setCurrent reports whether the folder has tabs", () => {
      expect(store.setCurrent("/empty")).toBe(false);
      store.add(shell, null);
      expect(store.setCurrent(null)).toBe(true);
    });

    it("moves tabs to the edges and ignores tabs from other folders", () => {
      const a = store.add(claude, "/a");
      const b = store.add(shell, "/a");
      const c = store.add(shell, "/a");
      const other = store.add(shell, "/b");
      const keys = () => store.visible.map((s) => s.key);
      store.move(a.key, 99);
      expect(keys()).toEqual([b.key, c.key, a.key]);
      store.move(a.key, -3);
      expect(keys()).toEqual([a.key, b.key, c.key]);
      store.move(c.key, 0);
      expect(keys()).toEqual([c.key, a.key, b.key]);
      store.move(other.key, 0);
      expect(keys()).toEqual([c.key, a.key, b.key]);
      expect(store.list.at(-1)!.key).toBe(other.key);
    });

    it("moving a single tab is a no-op", () => {
      const a = store.add(claude, "/a");
      store.move(a.key, 0);
      store.move(a.key, 5);
      expect(store.visible.map((s) => s.key)).toEqual([a.key]);
    });
  });

  describe("recents", () => {
    it("de-duplicates, keeps the newest first and caps at 8", () => {
      for (let i = 0; i < 10; i++) store.setCurrent(`/f${i}`);
      store.setCurrent("/f5");
      expect(store.recents).toEqual(["/f5", "/f9", "/f8", "/f7", "/f6", "/f4", "/f3", "/f2"]);
      store.setCurrent(null);
      expect(store.recents[0]).toBe("/f5");
      expect(store.current).toBeNull();
    });

    it("caps and filters restored recents", () => {
      const next = new SessionStore();
      const recents = [...Array(10).keys()].map((i) => `/r${i}`);
      next.restore({ version: 1, root: null, recents: [1 as unknown as string, ...recents], sessions: [], active: {} });
      expect(next.recents).toEqual(recents.slice(0, 8));
    });
  });

  describe("tab ids", () => {
    const exact = {
      name: "Claude",
      command: 'claude --session-id "$ORANGERY_TAB_ID"',
      resume: 'claude --resume "$ORANGERY_TAB_ID"',
    };
    const T1 = "0c07269b-e130-4f68-a77d-5d7e022b324f";
    const T2 = "38b25fb1-e082-46c0-9d46-06a6bc984b1c";
    const state = (sessions: SavedSession[]): SavedState => ({
      version: 1,
      root: "/a",
      recents: [],
      sessions,
      active: {},
    });

    it("gives every new tab its own UUID", () => {
      const a = store.add(claude, "/a");
      const b = store.add(claude, "/a");
      expect(a.tabId).toMatch(/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/);
      expect(b.tabId).not.toBe(a.tabId);
    });

    it("keeps tab ids across a save and restore", () => {
      const a = store.add(exact, "/a");
      const b = store.add(exact, "/a");
      const saved = parseSaved(JSON.parse(JSON.stringify(store.serialize())))!;
      const next = new SessionStore();
      next.restore(saved);
      expect(next.list.map((s) => s.tabId)).toEqual([a.tabId, b.tabId]);
    });

    it("resumes every tab whose resume command names its tab id", () => {
      const next = new SessionStore();
      next.restore(
        state([
          { profile: exact, folder: "/a", name: "", tabId: T1 },
          { profile: exact, folder: "/a", name: "", tabId: T2 },
        ]),
      );
      expect(next.list.map((s) => [s.tabId, s.resume])).toEqual([
        [T1, true],
        [T2, true],
      ]);
    });

    it("still resumes only the first tab per folder for folder-wide resume commands", () => {
      const next = new SessionStore();
      next.restore(
        state([
          { profile: claude, folder: "/a", name: "", tabId: T1 },
          { profile: claude, folder: "/a", name: "", tabId: T2 },
          { profile: claude, folder: "/b", name: "" },
          { profile: exact, folder: "/a", name: "" },
        ]),
      );
      expect(next.list.map((s) => s.resume)).toEqual([true, false, true, true]);
    });

    it("resumes every sandboxed tab: each has a sandbox, and so a conversation, of its own", () => {
      const boxed = {
        name: "Claude",
        command: "claude",
        resume: "claude --resume",
        sandbox: { provider: "sbx" as const, agent: "claude", args: [], resumeArgs: ["--continue"] },
      };
      const next = new SessionStore();
      next.restore(
        state([
          { profile: boxed, folder: "/a", name: "", tabId: T1 },
          { profile: boxed, folder: "/a", name: "", tabId: T2 },
          { profile: boxed, folder: "/a", name: "" },
        ]),
      );
      expect(next.list.map((s) => s.resume)).toEqual([true, true, true]);
    });

    it("keeps a conversation id saved by an earlier version until the app has its own copy", () => {
      const saved = "ABCDEF01-2345-4678-89AB-CDEF01234567";
      const store = new SessionStore();
      store.restore(parseSaved({ sessions: [{ profile: claude, folder: "/a", name: "", claudeSession: saved }] })!);
      // Passed to pty_spawn, which moves it into the tab's file if it has none.
      expect(store.list[0].legacyConversation).toBe(saved.toLowerCase());
      const next = new SessionStore();
      next.restore(parseSaved(JSON.parse(JSON.stringify(store.serialize())))!);
      expect(next.list[0].legacyConversation).toBe(saved.toLowerCase());
      // New tabs have none: the file the agent's hook writes is the only copy.
      next.setCurrent("/a");
      expect(next.add(claude, "/a").legacyConversation).toBeUndefined();
      const bad = parseSaved({ sessions: [{ profile: claude, folder: "/a", name: "", claudeSession: "$(evil)" }] })!;
      expect(bad.sessions[0].claudeSession).toBeUndefined();
    });

    it("gives tabs saved before tab ids a fresh one", () => {
      const next = new SessionStore();
      next.restore(state([{ profile: claude, folder: "/a", name: "" }]));
      expect(next.list[0].tabId).toMatch(/^[0-9a-f-]{36}$/);
    });

    it.each([
      ["a UUID", T1, T1],
      ["an upper-case UUID", T1.toUpperCase(), T1],
      ["no id", undefined, undefined],
      ["garbage", "not-a-uuid", undefined],
      ["shell syntax", "$(touch /tmp/x)", undefined],
      ["a number", 42, undefined],
      ["a UUID with extra text", `${T1};ls`, undefined],
    ])("parseSaved keeps %s only if it is a UUID", (_, tabId, kept) => {
      const parsed = parseSaved({ sessions: [{ profile: claude, folder: "/a", name: "", tabId }] })!;
      expect(parsed.sessions[0].tabId).toBe(kept);
    });

    it("usesTabId spots the variable in any shell syntax", () => {
      expect(usesTabId('claude --resume "$ORANGERY_TAB_ID"')).toBe(true);
      expect(usesTabId('claude --resume "$env:ORANGERY_TAB_ID"')).toBe(true);
      expect(usesTabId("claude --continue")).toBe(false);
      expect(usesTabId("")).toBe(false);
    });
  });

  describe("serialize/restore", () => {
    it("keeps a sandboxed tab's profile id and the hosts allowed for it alone", () => {
      const boxed = {
        id: "claude-sbx",
        name: "Claude (sbx)",
        command: "claude",
        resume: "",
        sandbox: { provider: "sbx" as const, agent: "claude", args: [], resumeArgs: [] },
      };
      const store = new SessionStore();
      store.add(boxed, "/a").allowedHosts.push("registry.opentofu.org");
      const next = new SessionStore();
      next.restore(parseSaved(JSON.parse(JSON.stringify(store.serialize())))!);
      expect(next.list[0].profile.id).toBe("claude-sbx");
      expect(next.list[0].allowedHosts).toEqual(["registry.opentofu.org"]);
      const bad = parseSaved({
        sessions: [
          { profile: { ...boxed, id: "$(x)" }, folder: "/a", name: "", allowedHosts: ["ok.org", "--evil", 3] },
          { profile: { ...boxed, sandbox: undefined }, folder: "/a", name: "", allowedHosts: ["ok.org"] },
        ],
      })!;
      expect(bad.sessions[0].profile.id).toBeUndefined();
      expect(bad.sessions[0].allowedHosts).toEqual(["ok.org"]);
      // Only a sandboxed tab has a sandbox to allow hosts in.
      expect(bad.sessions[1].allowedHosts).toBeUndefined();
    });

    it("keeps the last real title, so a dormant restored tab shows it", () => {
      const store = new SessionStore();
      const s = store.add(claude, "/a");
      store.title(s.key, "✳ Metadata from contracts");
      // The spinner animating in front of the same title changes nothing saved.
      store.title(s.key, "⠂ Metadata from contracts");
      expect(s.lastTitle).toBe("Metadata from contracts");
      const saved = parseSaved(JSON.parse(JSON.stringify(store.serialize())))!;
      expect(saved.sessions[0].title).toBe("Metadata from contracts");

      const next = new SessionStore();
      next.restore(saved);
      const r = next.list[0];
      expect(r.started).toBe(false);
      expect(sessionLabel(r)).toBe("Metadata from contracts");
      // Once running, its own title wins; the user's name wins over both.
      next.title(r.key, "✳ Something new");
      expect(sessionLabel(r)).toBe("Something new");
      r.name = "Mine";
      expect(sessionLabel(r)).toBe("Mine");
    });

    it("a glyph-only title keeps the last real one", () => {
      const store = new SessionStore();
      const s = store.add(claude, "/a");
      store.title(s.key, "✳ Real");
      store.title(s.key, "✳");
      expect(s.lastTitle).toBe("Real");
      expect(sessionLabel(s)).toBe("Real");
    });

    it("parseSaved trims saved titles to printable text", () => {
      const long = "x".repeat(500);
      const parsed = parseSaved({
        sessions: [
          { profile: claude, folder: "/a", name: "", title: "a\x1b[31mb\nc" },
          { profile: claude, folder: "/a", name: "", title: long },
          { profile: claude, folder: "/a", name: "", title: 42 },
        ],
      })!;
      expect(parsed.sessions[0].title).toBe("a[31mbc");
      expect(parsed.sessions[1].title).toHaveLength(200);
      expect(parsed.sessions[2].title).toBeUndefined();
    });

    it("ignores out-of-range active indices", () => {
      const next = new SessionStore();
      next.restore({
        version: 1,
        root: "/a",
        recents: [],
        sessions: [
          { profile: claude, folder: "/a", name: "" },
          { profile: claude, folder: "/a", name: "" },
        ],
        active: { "/a": 5, "/nowhere": 0, "": 0 },
      });
      // The first restored tab stays active.
      expect(next.activeByFolder).toEqual({ "/a": next.list[0].key });
    });

    it("restores a valid active index", () => {
      const next = new SessionStore();
      next.restore({
        version: 1,
        root: null,
        recents: [],
        sessions: [
          { profile: shell, folder: null, name: "a" },
          { profile: shell, folder: null, name: "b" },
        ],
        active: { "": 1 },
      });
      next.setCurrent(null);
      expect(next.find(next.active!)!.name).toBe("b");
      expect(next.list.map((s) => s.resume)).toEqual([false, false]);
    });

    it("drops active entries pointing at removed tabs", () => {
      const a = store.add(claude, "/a");
      store.activeByFolder["/gone"] = 42;
      const saved = store.serialize();
      expect(saved.active).toEqual({ "/a": 0 });
      expect(saved.root).toBe("/a");
      expect(saved.sessions).toEqual([
        {
          profile: { name: "Claude", command: "claude", resume: "claude --continue" },
          folder: "/a",
          name: "",
          tabId: a.tabId,
        },
      ]);
      // The snapshot is a copy.
      saved.sessions[0].profile.name = "x";
      expect(a.profile.name).toBe("Claude");
    });
  });
});

describe("sessionLabel", () => {
  const base = new SessionStore().add({ name: "Claude", command: "claude", resume: "" }, null);
  it("prefers the user's name, then the title without spinner glyphs, then the profile", () => {
    expect(sessionLabel({ ...base, name: "mine", title: "⠋ Working" })).toBe("mine");
    expect(sessionLabel({ ...base, title: "⠋ Working" })).toBe("Working");
    expect(sessionLabel({ ...base, title: "✳ " })).toBe("Claude");
    expect(sessionLabel(base)).toBe("Claude");
  });

  it("keys home sessions by the empty string", () => {
    expect(folderKey(null)).toBe("");
    expect(folderKey("/a")).toBe("/a");
  });
});

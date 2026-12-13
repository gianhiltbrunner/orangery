import { beforeEach, describe, expect, it } from "vitest";
import { IDLE_MS, parseSaved, SessionStore, WORK_MS } from "./session-store.svelte";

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
    store.output(bg.key, 0);
    store.output(bg.key, WORK_MS);
    expect(bg.status).toBe("busy");
    store.tick(WORK_MS + IDLE_MS + 1);
    expect(bg.status).toBe("attention");
    expect(alerts).toEqual(["Claude: Finished or waiting for input"]);
  });

  it("does not flag short bursts or sessions the user is watching", () => {
    const s = store.add(claude, "/a");
    store.output(s.key, 0);
    store.output(s.key, WORK_MS);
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

  it("rejects malformed saved files", () => {
    expect(parseSaved("nope")).toBeNull();
    expect(parseSaved({ sessions: [{ profile: { name: 1 } }, { profile: { command: "x" } }] })?.sessions).toEqual([
      { profile: { name: "Session", command: "x", resume: "" }, folder: null, name: "" },
    ]);
  });
});

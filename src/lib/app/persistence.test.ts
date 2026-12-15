import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { makeWorkspace } from "../../test/workspace-fixture";
import { closeWindow, restore, stateNameFor, StateSaver } from "./persistence";

const shell = { name: "Shell", command: "", resume: "" };

/** A saved sessions file with one tab per folder. */
const saved = (root: string | null, file: string | null = null, folders = ["/r"]) => ({
  version: 1,
  root,
  recents: folders,
  sessions: folders.map((f) => ({ profile: shell, folder: f, name: "", tabId: crypto.randomUUID() })),
  active: {},
  file,
});

function setup(state: unknown, opts: { isMain?: boolean; lastRoot?: string | null } = {}) {
  const w = makeWorkspace();
  const order: string[] = [];
  vi.spyOn(w.settings, "load").mockImplementation(async () => void order.push("settings"));
  const setRoot = w.ws.setRoot.bind(w.ws);
  vi.spyOn(w.ws, "setRoot").mockImplementation(async (p) => (order.push(`root ${p}`), setRoot(p)));
  const openFile = w.ws.openFile.bind(w.ws);
  vi.spyOn(w.ws, "openFile").mockImplementation((p, ...rest) => (order.push(`file ${p}`), openFile(p, ...rest)));
  const deps = {
    loadState: vi.fn(async () => state),
    mcpRunning: vi.fn(async () => false),
    lastRoot: () => opts.lastRoot ?? null,
    mark: (m: string) => order.push(m),
  };
  const applyAppearance = () => order.push("appearance");
  const run = () => restore(w.ws, { isMain: opts.isMain ?? true, stateName: "sessions", applyAppearance }, deps);
  return { ...w, order, run, deps };
}

describe("restore", () => {
  it("loads settings, then the folder, then its file, and is ready last", async () => {
    const t = setup(saved("/r", "/r/a.ts"));
    const ready: boolean[] = [];
    t.ws.setRoot = new Proxy(t.ws.setRoot, {
      apply: (f, self, args) => (ready.push(t.ws.ready), Reflect.apply(f, self, args)),
    });
    await t.run();
    expect(t.order).toEqual(["settings", "settings_loaded", "appearance", "root /r", "file /r/a.ts", "root_opened"]);
    expect(ready).toEqual([false]);
    expect(t.ws.ready).toBe(true);
    expect(t.settings.mcpRunning).toBe(false);
    expect(t.store.visible).toHaveLength(1);
    expect(t.ws.selected).toBe("/r/a.ts");
  });

  it("doesn't reopen a file from outside the folder", async () => {
    const t = setup(saved("/r", "/rx/a.ts"));
    await t.run();
    expect(t.ws.selected).toBeNull();
  });

  it("opens no folder when the setting is off", async () => {
    const t = setup(saved("/r", "/r/a.ts"));
    t.settings.reopenLastFolder = false;
    vi.spyOn(t.settings, "load").mockResolvedValue();
    await t.run();
    expect(t.ws.root).toBeNull();
    expect(t.store.current).toBeNull();
  });

  it("opens the startup profile when the folder has no tabs", async () => {
    const t = setup(saved("/r", null, []));
    t.settings.profiles[0].enabled = true;
    t.settings.startup = t.settings.profiles[0].id;
    await t.run();
    expect(t.store.visible.map((s) => s.folder)).toEqual(["/r"]);
  });

  it("falls back to the last folder of older builds in the main window", async () => {
    const t = setup(null, { lastRoot: "/old" });
    await t.run();
    expect(t.ws.root).toBe("/old");
  });

  it("starts a new window empty", async () => {
    const t = setup(null, { isMain: false, lastRoot: "/old" });
    t.settings.profiles[0].enabled = true;
    t.settings.startup = t.settings.profiles[0].id;
    await t.run();
    expect(t.ws.root).toBeNull();
    expect(t.store.list).toHaveLength(0);
    expect(t.ws.ready).toBe(true);
  });

  it("starts fresh from a damaged or unreadable sessions file", async () => {
    const t = setup({ version: 99, garbage: true });
    await t.run();
    expect(t.ws.ready).toBe(true);
    const u = setup(null);
    u.deps.loadState.mockRejectedValue("io");
    await u.run();
    expect(u.ws.ready).toBe(true);
  });
});

describe("saving", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("names state files per window", () => {
    expect(stateNameFor("main")).toBe("sessions");
    expect(stateNameFor("win-2")).toBe("sessions-win-2");
  });

  it("saves 300 ms after the last change", () => {
    const save = vi.fn(async () => {});
    const saver = new StateSaver("sessions", save);
    saver.schedule({ n: 1 });
    vi.advanceTimersByTime(200);
    saver.schedule({ n: 2 });
    vi.advanceTimersByTime(299);
    expect(save).not.toHaveBeenCalled();
    vi.advanceTimersByTime(1);
    expect(save).toHaveBeenCalledExactlyOnceWith("sessions", { n: 2 });
  });

  it("a failing save is ignored", async () => {
    const saver = new StateSaver(
      "sessions",
      vi.fn(async () => Promise.reject("disk full")),
    );
    saver.schedule({});
    await vi.runAllTimersAsync();
  });

  it("closing the window drops the pending save and saves nothing after", async () => {
    const save = vi.fn(async () => {});
    const saver = new StateSaver("sessions", save);
    const { ws } = makeWorkspace();
    const forget = vi.fn(async () => {});
    saver.schedule({ n: 1 });
    expect(await closeWindow(ws, saver, forget)).toBe(true);
    expect(forget).toHaveBeenCalled();
    saver.schedule({ n: 2 });
    await vi.runAllTimersAsync();
    expect(save).not.toHaveBeenCalled();
    expect(saver.closed).toBe(true);
  });

  it("keeping unsaved edits keeps the window and its saving", async () => {
    const save = vi.fn(async () => {});
    const saver = new StateSaver("sessions", save);
    const { ws } = makeWorkspace({ canLeave: vi.fn(async () => false) });
    const forget = vi.fn(async () => {});
    saver.schedule({ n: 1 });
    expect(await closeWindow(ws, saver, forget)).toBe(false);
    expect(forget).not.toHaveBeenCalled();
    await vi.runAllTimersAsync();
    expect(save).toHaveBeenCalledOnce();
  });
});

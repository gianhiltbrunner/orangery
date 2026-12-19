// @vitest-environment happy-dom
import { cleanup, fireEvent, render, screen } from "@testing-library/svelte";
import { tick } from "svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { themeById, type TerminalColors } from "./themes";

// xterm needs a real canvas and layout, so a fake stands in: it records its
// options and lets tests fire its events.
const xterm = vi.hoisted(() => {
  class FakeTerminal {
    static all: FakeTerminal[] = [];
    options: Record<string, unknown>;
    cols = 80;
    rows = 24;
    written: string[] = [];
    /** Callbacks of writes xterm hasn't "parsed" yet; `parsed()` runs them. */
    pending: (() => void)[] = [];
    modes = { bracketedPasteMode: false };
    focused = 0;
    disposed = false;
    data?: (d: string) => void;
    resize?: (s: { cols: number; rows: number }) => void;
    bell?: () => void;
    title?: (t: string) => void;
    osc = new Map<number, (data: string) => boolean>();
    parser = { registerOscHandler: (code: number, f: (data: string) => boolean) => this.osc.set(code, f) };
    constructor(options: Record<string, unknown>) {
      this.options = { ...options };
      FakeTerminal.all.push(this);
    }
    addons: unknown[] = [];
    refreshed: [number, number][] = [];
    loadAddon(a: unknown) {
      this.addons.push(a);
    }
    refresh(start: number, end: number) {
      this.refreshed.push([start, end]);
    }
    open() {}
    keys?: (e: KeyboardEvent) => boolean;
    /** What the user selected with the mouse. */
    selection = "";
    attachCustomKeyEventHandler(f: (e: KeyboardEvent) => boolean) {
      this.keys = f;
    }
    hasSelection() {
      return this.selection !== "";
    }
    getSelection() {
      return this.selection;
    }
    write(s: string | Uint8Array, cb?: () => void) {
      this.written.push(typeof s === "string" ? s : new TextDecoder().decode(s));
      if (cb) this.pending.push(cb);
    }
    parsed() {
      for (const cb of this.pending.splice(0)) cb();
    }
    /** xterm resizing itself (e.g. on fit). */
    resizeTo(cols: number, rows: number) {
      [this.cols, this.rows] = [cols, rows];
      this.resize?.({ cols, rows });
    }
    focus() {
      this.focused++;
    }
    dispose() {
      this.disposed = true;
    }
    onData(f: (d: string) => void) {
      this.data = f;
    }
    onResize(f: (s: { cols: number; rows: number }) => void) {
      this.resize = f;
    }
    onBell(f: () => void) {
      this.bell = f;
    }
    onTitleChange(f: (t: string) => void) {
      this.title = f;
    }
  }
  const fits = { count: 0 };
  class FakeFit {
    fit() {
      fits.count++;
    }
  }
  /** The WebGL renderer: one per load; tests can lose its context or make it fail. */
  class FakeWebgl {
    static all: FakeWebgl[] = [];
    static fail = false;
    disposed = false;
    lost?: () => void;
    constructor() {
      if (FakeWebgl.fail) throw new Error("no WebGL");
      FakeWebgl.all.push(this);
    }
    onContextLoss(f: () => void) {
      this.lost = f;
    }
    dispose() {
      this.disposed = true;
    }
  }
  return { FakeTerminal, FakeFit, FakeWebgl, fits, webLinks: [] as unknown[][] };
});

const ipc = vi.hoisted(() => ({
  calls: [] as [string, ...unknown[]][],
  spawn: { result: Promise.resolve(7) as Promise<number> },
  onData: null as ((b: Uint8Array) => void) | null,
}));

const events = vi.hoisted(() => ({ handlers: new Map<string, (e: { payload: unknown }) => void>(), unlistened: 0 }));

const observers = vi.hoisted(() => ({ callbacks: [] as (() => void)[] }));

vi.mock("@xterm/xterm", () => ({ Terminal: xterm.FakeTerminal }));
vi.mock("@xterm/addon-fit", () => ({ FitAddon: xterm.FakeFit }));
vi.mock("@xterm/addon-web-links", () => ({
  WebLinksAddon: class {
    constructor(...args: unknown[]) {
      xterm.webLinks.push(args);
    }
  },
}));
vi.mock("@xterm/addon-webgl", () => ({ WebglAddon: xterm.FakeWebgl }));
vi.mock("@xterm/xterm/css/xterm.css", () => ({}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: (name: string, f: (e: { payload: unknown }) => void) => {
    events.handlers.set(name, f);
    ipc.calls.push(["listen", name]);
    return Promise.resolve(() => events.unlistened++);
  },
}));
vi.mock("./ipc", () => ({
  ptySpawn: (
    session: number,
    tabId: string,
    cwd: string | null,
    cols: number,
    rows: number,
    onData: (b: Uint8Array) => void,
    spec?: { args: string[] } | null,
  ) => {
    ipc.calls.push(["spawn", session, tabId, cwd, cols, rows]);
    if (spec) ipc.calls.push(["sandbox-args", spec.args]);
    ipc.onData = onData;
    return ipc.spawn.result;
  },
  ptyWrite: (id: number, data: string, unless?: unknown) =>
    ipc.calls.push(unless === undefined ? ["write", id, data] : ["write", id, data, unless]),
  ptyResize: (id: number, cols: number, rows: number) => ipc.calls.push(["resize", id, cols, rows]),
  ptyKill: (id: number) => ipc.calls.push(["kill", id]),
  ptyAck: (id: number, bytes: number) => ipc.calls.push(["ack", id, bytes]),
  sandboxPrepare: () => Promise.resolve(),
  openLink: (url: string) => {
    ipc.calls.push(["open-link", url]);
    return Promise.resolve();
  },
  webLink: (url: string) => url.startsWith("https://"),
}));

import TerminalHost from "../test/TerminalHost.svelte";
import Terminal from "./Terminal.svelte";

const light = themeById("light")!.terminal;
const TAB = "00000000-0000-4000-8000-000000000001";
const nord = themeById("nord")!.terminal;

beforeEach(() => {
  xterm.FakeTerminal.all.length = 0;
  xterm.fits.count = 0;
  xterm.FakeWebgl.all.length = 0;
  xterm.FakeWebgl.fail = false;
  ipc.calls.length = 0;
  ipc.spawn.result = Promise.resolve(7);
  events.handlers.clear();
  events.unlistened = 0;
  Object.defineProperty(document, "fonts", { configurable: true, value: { load: () => Promise.resolve([]) } });
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(f: () => void) {
        observers.callbacks.push(f);
      }
      observe() {}
      disconnect() {}
    },
  );
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  observers.callbacks.length = 0;
});

/** The terminal's box resizes (the observer's frame runs at once); it has a size. */
function boxResized() {
  vi.stubGlobal("requestAnimationFrame", (f: FrameRequestCallback) => (f(0), 1));
  Object.defineProperty(document.querySelector(".terminal")!, "clientWidth", { configurable: true, value: 640 });
  for (const f of observers.callbacks) f();
}

type Props = {
  active?: boolean;
  theme?: TerminalColors;
  fontSize?: number;
  command?: string | null;
  plain?: string | null;
  newline?: { data: string; programs: string[] } | null;
  onsignal?: (s: unknown) => void;
  ontitle?: (t: string) => void;
  onexit?: () => void;
  onoutput?: () => void;
  sandbox?: { agent: string; args: string[]; fresh?: string[] } | null;
};

/** Renders a terminal and waits for it to start (fonts load, then xterm opens). */
async function setup(props: Props = {}) {
  const all = { active: true, theme: light, fontSize: 13, session: 1, tabId: TAB, cwd: "/r", command: null, ...props };
  const r = render(Terminal, all);
  await vi.waitFor(() => expect(xterm.FakeTerminal.all).toHaveLength(1));
  await vi.waitFor(() => expect(ipc.calls.some((c) => c[0] === "resize")).toBe(true));
  const term = xterm.FakeTerminal.all[0];
  return { ...r, term, props: all };
}

/** A terminal inside TerminalHost, whose props change one at a time. */
async function hosted(initial: { active: boolean; theme: TerminalColors; fontSize: number }) {
  const r = render(TerminalHost, { initial });
  await vi.waitFor(() => expect(ipc.calls.some((c) => c[0] === "resize")).toBe(true));
  const set = async (next: Partial<typeof initial>) => {
    r.component.set(next);
    await tick();
  };
  return { term: xterm.FakeTerminal.all[0], set };
}

describe("Copy", () => {
  it("copies the selection on ⌘C itself, and leaves ⌘C to the program without one", async () => {
    vi.stubGlobal("navigator", { ...navigator, platform: "MacIntel", userAgent: "Macintosh" });
    const writeText = vi.fn(() => Promise.resolve());
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
    const { term } = await setup();
    const cmdC = () => new KeyboardEvent("keydown", { code: "KeyC", key: "c", metaKey: true, cancelable: true });
    expect(term.keys!(cmdC())).toBe(true);
    expect(writeText).not.toHaveBeenCalled();
    term.selection = "tofu init";
    const e = cmdC();
    expect(term.keys!(e)).toBe(false);
    expect(e.defaultPrevented).toBe(true);
    expect(writeText).toHaveBeenCalledWith("tofu init");
  });
});

describe("Terminal colours", () => {
  it("opens with the theme's colours", async () => {
    const { term } = await setup({ theme: nord });
    expect(term.options.theme).toEqual(nord);
  });

  it("opens clicked links (OSC 8 and plain addresses) in the browser, showing the address on hover", async () => {
    xterm.webLinks.length = 0;
    const { term } = await setup({ theme: nord });
    type Handler = {
      activate: (e: MouseEvent, u: string) => void;
      hover: (e: MouseEvent, u: string) => void;
      leave: () => void;
      allowNonHttpProtocols: boolean;
    };
    const handler = term.options.linkHandler as Handler;
    expect(handler.allowNonHttpProtocols).toBe(false);
    const host = document.querySelector<HTMLElement>(".terminal")!;
    handler.hover(new MouseEvent("mouseover"), "https://github.com/o/r/pull/82");
    expect(host.title).toBe("https://github.com/o/r/pull/82");
    handler.leave();
    expect(host.title).toBe("");
    handler.hover(new MouseEvent("mouseover"), "javascript:alert(1)");
    expect(host.title).toBe("");
    handler.activate(new MouseEvent("click"), "https://github.com/o/r/pull/82");
    // The plain-address addon gets the same handlers.
    expect(xterm.webLinks).toHaveLength(1);
    const [activate, options] = xterm.webLinks[0] as [Handler["activate"], { hover: unknown; leave: unknown }];
    expect([activate, options.hover, options.leave]).toEqual([handler.activate, handler.hover, handler.leave]);
    activate(new MouseEvent("click"), "https://example.com/x");
    expect(ipc.calls.filter((c) => c[0] === "open-link")).toEqual([
      ["open-link", "https://github.com/o/r/pull/82"],
      ["open-link", "https://example.com/x"],
    ]);
  });

  it("copies the colours rather than handing xterm the theme object", async () => {
    const { term } = await setup({ theme: nord });
    expect(term.options.theme).not.toBe(nord);
  });

  it("switches colours when the theme changes, without refitting or grabbing focus", async () => {
    const { term, set } = await hosted({ active: true, theme: light, fontSize: 13 });
    const [fits, focused] = [xterm.fits.count, term.focused];
    await set({ theme: nord });
    expect(term.options.theme).toEqual(nord);
    await set({ theme: themeById("solarized-light")!.terminal });
    expect(term.options.theme).toEqual(themeById("solarized-light")!.terminal);
    expect(xterm.fits.count).toBe(fits);
    expect(term.focused).toBe(focused);
  });

  it("switches colours of a hidden terminal too", async () => {
    const { term, set } = await hosted({ active: false, theme: light, fontSize: 13 });
    await set({ theme: nord });
    expect(term.options.theme).toEqual(nord);
    expect(term.focused).toBe(0);
  });

  it("refits when the font size changes, and only then", async () => {
    const { term, set } = await hosted({ active: true, theme: light, fontSize: 13 });
    const fits = xterm.fits.count;
    await set({ fontSize: 16 });
    expect(term.options.fontSize).toBe(16);
    expect(xterm.fits.count).toBe(fits + 1);
    await set({ theme: nord });
    expect(xterm.fits.count).toBe(fits + 1);
    expect(term.options.fontSize).toBe(16);
  });

  it("focuses when it becomes the active tab, refitting only if its box resized while hidden", async () => {
    const { term, set } = await hosted({ active: false, theme: light, fontSize: 13 });
    const [focused, fits] = [term.focused, xterm.fits.count];
    await set({ active: true });
    expect(term.focused).toBe(focused + 1);
    expect(xterm.fits.count).toBe(fits);
    await set({ active: false });
    boxResized();
    boxResized();
    // Hidden: no refit on every frame of a window drag.
    expect(xterm.fits.count).toBe(fits);
    await set({ active: true });
    expect(xterm.fits.count).toBe(fits + 1);
    await set({ active: false });
    await set({ active: true });
    expect(xterm.fits.count).toBe(fits + 1);
  });

  it("refits right away when the active tab's box resizes", async () => {
    await hosted({ active: true, theme: light, fontSize: 13 });
    const fits = xterm.fits.count;
    boxResized();
    expect(xterm.fits.count).toBe(fits + 1);
  });

  it("keeps 5000 lines of scrollback", async () => {
    const { term } = await setup();
    expect(term.options.scrollback).toBe(5_000);
  });
});

describe("Terminal session", () => {
  it("spawns a pty in its folder at its size and types the command", async () => {
    await setup({ command: "claude" });
    await vi.waitFor(() => expect(ipc.calls).toContainEqual(["write", 7, "claude\r"]));
    expect(ipc.calls.find((c) => c[0] === "spawn")).toEqual(["spawn", 1, TAB, "/r", 80, 24]);
    expect(ipc.calls).toContainEqual(["resize", 7, 80, 24]);
  });

  it("types nothing for a plain shell", async () => {
    await setup({ command: null });
    expect(ipc.calls.filter((c) => c[0] === "write")).toEqual([]);
  });

  it("writes pty output to xterm and reports it", async () => {
    const onoutput = vi.fn();
    const { term } = await setup({ onoutput });
    ipc.onData!(new TextEncoder().encode("hello"));
    expect(term.written).toContain("hello");
    expect(onoutput).toHaveBeenCalledOnce();
  });

  it("sends keystrokes and resizes to the pty", async () => {
    const { term } = await setup();
    term.data!("ls\r");
    term.resizeTo(100, 30);
    expect(ipc.calls).toContainEqual(["write", 7, "ls\r"]);
    await vi.waitFor(() => expect(ipc.calls).toContainEqual(["resize", 7, 100, 30]));
  });

  const enter = (shiftKey = true) => new KeyboardEvent("keydown", { key: "Enter", shiftKey });
  const writes = () => ipc.calls.filter((c) => c[0] === "write").map((c) => c[2]);

  it("sends the agent's new line for Shift+Enter, after text an input method had pending", async () => {
    const { term } = await setup({ newline: { data: "\x1b\r", programs: ["claude"] } });
    expect(term.keys!(enter())).toBe(true);
    term.data!("요");
    term.data!("\r");
    // Only that one key: a plain Enter, or pasted text, stays as it is.
    expect(term.keys!(enter(false))).toBe(true);
    term.data!("\r");
    expect(writes()).toEqual(["요", "\x1b\r", "\r"]);
    // Once the agent has ended, its shell gets a plain Enter.
    expect(ipc.calls).toContainEqual(["write", 7, "\x1b\r", { programs: ["claude"], data: "\r" }]);
  });

  it("leaves Shift+Enter as Enter where no agent runs", async () => {
    const { term } = await setup();
    term.keys!(enter());
    term.data!("\r");
    expect(writes()).toEqual(["\r"]);
  });

  it("gives the pty only the final size of a resize storm", async () => {
    const { term } = await setup();
    vi.useFakeTimers();
    const resizes = () => ipc.calls.filter((c) => c[0] === "resize");
    const before = resizes().length;
    for (let cols = 81; cols <= 100; cols++) {
      term.resizeTo(cols, 30);
      vi.advanceTimersByTime(16);
    }
    expect(resizes()).toHaveLength(before);
    vi.advanceTimersByTime(100);
    expect(resizes().slice(before)).toEqual([["resize", 7, 100, 30]]);
  });

  it("acknowledges output once xterm has parsed it, in batches", async () => {
    const { term } = await setup();
    vi.useFakeTimers();
    const acks = () => ipc.calls.filter((c) => c[0] === "ack");
    ipc.onData!(new Uint8Array(100));
    ipc.onData!(new Uint8Array(50));
    vi.advanceTimersByTime(50);
    expect(acks()).toEqual([]);
    term.parsed();
    expect(acks()).toEqual([]);
    vi.advanceTimersByTime(16);
    expect(acks()).toEqual([["ack", 7, 150]]);
    // A lot at once is acknowledged right away.
    ipc.onData!(new Uint8Array(300 * 1024));
    term.parsed();
    expect(acks()).toEqual([
      ["ack", 7, 150],
      ["ack", 7, 300 * 1024],
    ]);
  });

  it("acknowledges output of a hidden tab too, once its turn to be parsed came", async () => {
    const { term } = await setup({ active: false });
    ipc.onData!(new Uint8Array(10));
    // Hidden output waits for the shared budget's next tick (output-gate.ts).
    expect(term.written).toHaveLength(0);
    await vi.waitFor(() => expect(term.written).toHaveLength(1));
    term.parsed();
    await vi.waitFor(() => expect(ipc.calls).toContainEqual(["ack", 7, 10]));
  });

  it("acknowledges output from before the spawn resolved to the new pty", async () => {
    let resolve!: (id: number) => void;
    ipc.spawn.result = new Promise((r) => (resolve = r));
    render(Terminal, { active: true, theme: light, fontSize: 13, session: 1, tabId: TAB, cwd: null });
    await vi.waitFor(() => expect(ipc.calls.some((c) => c[0] === "spawn")).toBe(true));
    ipc.onData!(new Uint8Array(42));
    xterm.FakeTerminal.all[0].parsed();
    resolve(4);
    await vi.waitFor(() => expect(ipc.calls).toContainEqual(["ack", 4, 42]));
  });

  it("drops unacknowledged output of a pty that's gone", async () => {
    const { term } = await setup();
    ipc.onData!(new Uint8Array(10));
    events.handlers.get("pty-exit")!({ payload: 7 });
    term.parsed();
    await new Promise((r) => setTimeout(r, 40));
    expect(ipc.calls.filter((c) => c[0] === "ack")).toEqual([]);
  });

  it("reports a failed spawn in the terminal", async () => {
    ipc.spawn.result = Promise.reject("no shell");
    render(Terminal, { active: true, theme: light, fontSize: 13, session: 1, tabId: TAB, cwd: null });
    await vi.waitFor(() =>
      expect(xterm.FakeTerminal.all[0]?.written.join("")).toContain("Failed to start shell: no shell"),
    );
  });

  it("turns the bell, OSC notifications and title changes into callbacks", async () => {
    const onsignal = vi.fn();
    const ontitle = vi.fn();
    const { term } = await setup({ onsignal, ontitle });
    term.bell!();
    expect(onsignal).toHaveBeenLastCalledWith({ kind: "notify", message: "" });
    expect(term.osc.get(9)!("Build done")).toBe(true);
    expect(onsignal).toHaveBeenLastCalledWith(expect.objectContaining({ kind: "notify", message: "Build done" }));
    expect([...term.osc.keys()].sort((a, b) => a - b)).toEqual([9, 99, 777]);
    term.title!("claude: working");
    expect(ontitle).toHaveBeenCalledWith("claude: working");
  });

  it("starts a sandboxed agent fresh when it says there's nothing to resume", async () => {
    const onexit = vi.fn();
    const sandbox = { agent: "codex", args: ["resume", "--last"], fresh: [] };
    const { term } = await setup({ onexit, sandbox });
    expect(ipc.calls).toContainEqual(["sandbox-args", ["resume", "--last"]]);
    ipc.onData!(new TextEncoder().encode("No conversation found to continue\r\n"));
    events.handlers.get("pty-exit")!({ payload: 7 });
    await vi.waitFor(() => expect(ipc.calls).toContainEqual(["sandbox-args", []]));
    expect(term.written.join("")).toContain("starting a new conversation");
    expect(onexit).not.toHaveBeenCalled();
    // Only once: the fresh run's own exit is an exit.
    ipc.onData!(new TextEncoder().encode("No conversation found to continue\r\n"));
    events.handlers.get("pty-exit")!({ payload: 7 });
    expect(onexit).toHaveBeenCalledOnce();
  });

  it("treats other early exits of a resumed sandbox as exits", async () => {
    const onexit = vi.fn();
    await setup({ onexit, sandbox: { agent: "claude", args: ["--continue"], fresh: [] } });
    ipc.onData!(new TextEncoder().encode("Bye!\r\n"));
    events.handlers.get("pty-exit")!({ payload: 7 });
    expect(onexit).toHaveBeenCalledOnce();
    expect(ipc.calls.filter((c) => c[0] === "sandbox-args")).toHaveLength(1);
  });

  it("listens for exits before spawning, and handles one that beats the spawn", async () => {
    let resolve!: (id: number) => void;
    ipc.spawn.result = new Promise((r) => (resolve = r));
    const onexit = vi.fn();
    render(Terminal, { active: true, theme: light, fontSize: 13, session: 1, tabId: TAB, cwd: null, onexit });
    await vi.waitFor(() => expect(ipc.calls.some((c) => c[0] === "spawn")).toBe(true));
    const order = ipc.calls.map((c) => c[0]);
    expect(order.indexOf("listen")).toBeLessThan(order.indexOf("spawn"));
    events.handlers.get("pty-exit")!({ payload: 3 });
    events.handlers.get("pty-exit")!({ payload: 5 });
    expect(onexit).not.toHaveBeenCalled();
    resolve(5);
    await vi.waitFor(() => expect(onexit).toHaveBeenCalledOnce());
    expect(xterm.FakeTerminal.all[0].written.join("")).toContain("[process exited]");
    expect(ipc.calls).not.toContainEqual(["resize", 5, 80, 24]);
  });

  it("types nothing while a sandbox's fresh start is spawning, then into the new pty", async () => {
    const sandbox = { agent: "codex", args: ["resume", "--last"], fresh: [] };
    const { component } = await setup({ sandbox });
    let resolve!: (id: number) => void;
    ipc.spawn.result = new Promise((r) => (resolve = r));
    ipc.onData!(new TextEncoder().encode("No conversation found to continue\r\n"));
    events.handlers.get("pty-exit")!({ payload: 7 });
    await vi.waitFor(() => expect(ipc.calls).toContainEqual(["sandbox-args", []]));
    expect(component.type("@a.ts ")).toBe(false);
    resolve(8);
    await vi.waitFor(() => expect(component.type("@a.ts ")).toBe(true));
    expect(ipc.calls).toContainEqual(["write", 8, "@a.ts "]);
    expect(ipc.calls.filter((c) => c[0] === "write" && c[1] === 7)).toEqual([]);
  });

  it("reports its own pty's exit only", async () => {
    const onexit = vi.fn();
    const { term } = await setup({ onexit });
    events.handlers.get("pty-exit")!({ payload: 99 });
    expect(onexit).not.toHaveBeenCalled();
    events.handlers.get("pty-exit")!({ payload: 7 });
    expect(onexit).toHaveBeenCalledOnce();
    expect(term.written.join("")).toContain("[process exited]");
  });

  it("types text at the prompt through type()", async () => {
    const { component, term } = await setup();
    const focused = term.focused;
    expect(component.type("@a.ts ")).toBe(true);
    expect(ipc.calls).toContainEqual(["write", 7, "@a.ts "]);
    expect(term.focused).toBe(focused + 1);
  });

  it("types file names without control characters, as a paste when the program wants one", async () => {
    const { component, term } = await setup();
    component.type("@a\r\nrm -rf ~\x1b[201~\r.ts ");
    expect(ipc.calls).toContainEqual(["write", 7, "@arm -rf ~[201~.ts "]);
    term.modes.bracketedPasteMode = true;
    component.type("@b\n.ts ");
    expect(ipc.calls).toContainEqual(["write", 7, "\x1b[200~@b.ts \x1b[201~"]);
  });

  it("kills the pty and disposes xterm when unmounted", async () => {
    const { term, unmount } = await setup();
    unmount();
    expect(ipc.calls).toContainEqual(["kill", 7]);
    expect(term.disposed).toBe(true);
    await vi.waitFor(() => expect(events.unlistened).toBe(1));
  });

  it("kills a pty that finishes spawning after the terminal is gone", async () => {
    let resolve!: (id: number) => void;
    ipc.spawn.result = new Promise((r) => (resolve = r));
    const { unmount } = render(Terminal, {
      active: true,
      theme: light,
      fontSize: 13,
      session: 1,
      tabId: TAB,
      cwd: null,
    });
    await vi.waitFor(() => expect(ipc.calls.some((c) => c[0] === "spawn")).toBe(true));
    unmount();
    resolve(5);
    await vi.waitFor(() => expect(ipc.calls).toContainEqual(["kill", 5]));
  });
});

describe("Terminal rendering", () => {
  /** The WebGL addons not yet disposed. */
  const live = () => xterm.FakeWebgl.all.filter((w) => !w.disposed);

  it("loads WebGL for the active terminal only", async () => {
    const { term } = await setup({ active: true });
    expect(live()).toHaveLength(1);
    expect(term.addons).toContain(live()[0]);
  });

  it("starts a hidden terminal on the DOM renderer", async () => {
    await setup({ active: false });
    expect(xterm.FakeWebgl.all).toEqual([]);
  });

  it("drops WebGL when hidden and loads it again when shown, redrawing", async () => {
    const { term, set } = await hosted({ active: true, theme: light, fontSize: 13 });
    const first = live()[0];
    await set({ active: false });
    expect(first.disposed).toBe(true);
    expect(live()).toEqual([]);
    const refreshed = term.refreshed.length;
    await set({ active: true });
    expect(live()).toHaveLength(1);
    expect(live()[0]).not.toBe(first);
    expect(term.refreshed.slice(refreshed)).toEqual([[0, term.rows - 1]]);
  });

  it("disposes WebGL with the terminal", async () => {
    const { unmount } = await setup({ active: true });
    const webgl = live()[0];
    unmount();
    expect(webgl.disposed).toBe(true);
  });

  it("retries once after a lost context, then stays on the DOM renderer", async () => {
    const { set } = await hosted({ active: true, theme: light, fontSize: 13 });
    live()[0].lost!();
    expect(live()).toEqual([]);
    // Not right away: on the next activation.
    await set({ active: false });
    await set({ active: true });
    expect(live()).toHaveLength(1);
    // Lost again on the retry: no more tries.
    live()[0].lost!();
    await set({ active: false });
    await set({ active: true });
    expect(live()).toEqual([]);
    expect(xterm.FakeWebgl.all).toHaveLength(2);
  });

  it("keeps the DOM renderer where WebGL is unavailable", async () => {
    xterm.FakeWebgl.fail = true;
    const { term, set } = await hosted({ active: true, theme: light, fontSize: 13 });
    xterm.FakeWebgl.fail = false;
    await set({ active: false });
    await set({ active: true });
    expect(xterm.FakeWebgl.all).toEqual([]);
    expect(term.focused).toBeGreaterThan(0);
  });

  it("keeps a hidden terminal running: output, notifications, bell, titles and acks", async () => {
    const onoutput = vi.fn();
    const onsignal = vi.fn();
    const ontitle = vi.fn();
    const { term } = await setup({ active: false, onoutput, onsignal, ontitle });
    expect(xterm.FakeWebgl.all).toEqual([]);
    ipc.onData!(new TextEncoder().encode("working\x1b]9;Build done\x07"));
    expect(onoutput).toHaveBeenCalledOnce();
    // Parsed on the hidden budget's next tick, not dropped.
    await vi.waitFor(() => expect(term.written.join("")).toContain("working"));
    // xterm parses the hidden terminal's output like any other.
    expect(term.osc.get(9)!("Build done")).toBe(true);
    expect(onsignal).toHaveBeenLastCalledWith(expect.objectContaining({ kind: "notify", message: "Build done" }));
    term.bell!();
    expect(onsignal).toHaveBeenLastCalledWith({ kind: "notify", message: "" });
    term.title!("claude: done");
    expect(ontitle).toHaveBeenCalledWith("claude: done");
    term.parsed();
    await vi.waitFor(() => expect(ipc.calls.filter((c) => c[0] === "ack")).toEqual([["ack", 7, 22]]));
  });
});

describe("an agent refusing Orangery's options", () => {
  const command = 'claude --settings "$ORANGERY_CLAUDE_SETTINGS" --session-id "$ORANGERY_TAB_ID"';
  const say = (text: string) => ipc.onData!(new TextEncoder().encode(text));

  it("offers to start the profile's own command", async () => {
    await setup({ command, plain: "claude" });
    expect(screen.queryByRole("alert")).toBeNull();
    say("\x1b[31merror: unknown option '--session-id'\x1b[0m\r\n% ");
    await tick();
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toContain("--session-id");
    ipc.calls.length = 0;
    await fireEvent.click(screen.getByText("Start without Orangery's options"));
    expect(ipc.calls).toContainEqual(["write", 7, "claude\r"]);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("doesn't blame Orangery for an option of the user's own, or without a plain command", async () => {
    await setup({ command: `${command} --bogus`, plain: "claude --bogus" });
    say("error: unknown option '--bogus'\r\n");
    await tick();
    expect(screen.queryByRole("alert")).toBeNull();
    cleanup();
    xterm.FakeTerminal.all.length = 0;
    await setup({ command });
    say("error: unknown option '--session-id'\r\n");
    await tick();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("ignores the same words once the agent is long running", async () => {
    const now = vi.spyOn(performance, "now");
    try {
      now.mockReturnValue(1000);
      await setup({ command, plain: "claude" });
      now.mockReturnValue(1000 + 60_000);
      say("error: unknown option '--session-id'\r\n");
      await tick();
      expect(screen.queryByRole("alert")).toBeNull();
    } finally {
      now.mockRestore();
    }
  });

  it("can be dismissed", async () => {
    await setup({ command, plain: "claude" });
    say("error: unknown option '--settings'\r\n");
    await tick();
    await fireEvent.click(screen.getByTitle("Dismiss"));
    expect(screen.queryByRole("alert")).toBeNull();
  });
});

describe("hidden output on a budget", () => {
  it("writes what a hidden tab queued as soon as it's shown, before anything new", async () => {
    const r = await hosted({ active: false, theme: light, fontSize: 13 });
    const text = (s: string) => new TextEncoder().encode(s);
    ipc.onData!(text("queued "));
    await r.set({ active: true });
    ipc.onData!(text("new"));
    expect(r.term.written.join("")).toBe("queued new");
  });

  it("writes a hidden tab's queued output before its exit notice", async () => {
    const { term } = await setup({ active: false });
    ipc.onData!(new TextEncoder().encode("last words"));
    events.handlers.get("pty-exit")!({ payload: 7 });
    const all = term.written.join("");
    expect(all.indexOf("last words")).toBeGreaterThanOrEqual(0);
    expect(all.indexOf("last words")).toBeLessThan(all.indexOf("process exited"));
  });
});

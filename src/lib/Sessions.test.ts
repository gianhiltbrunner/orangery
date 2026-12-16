// @vitest-environment happy-dom
import { ask } from "@tauri-apps/plugin-dialog";
import { fireEvent, render, screen, within } from "@testing-library/svelte";
import { tick } from "svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { mounted, stub, typed } from "../test/TerminalStub.svelte";
import { BUSY_MS, SessionStore } from "./session-store.svelte";
import Sessions from "./Sessions.svelte";
import { Settings } from "./settings.svelte";
import { appearance } from "./theme.svelte";
import { themeById } from "./themes";

vi.mock("./Terminal.svelte", async () => ({ default: (await import("../test/TerminalStub.svelte")).default }));
vi.mock("@tauri-apps/plugin-dialog", () => ({ ask: vi.fn() }));

const askMock = vi.mocked(ask);

function setup(enabled = ["claude", "shell"]) {
  const store = new SessionStore();
  store.setCurrent("/r");
  const settings = new Settings();
  for (const p of settings.profiles) p.enabled = enabled.includes(p.id);
  const onsettings = vi.fn();
  const r = render(Sessions, { store, settings, onsettings });
  const profile = (id: string) => settings.profile(id)!;
  return { store, settings, onsettings, profile, ...r };
}

const tabs = () => screen.queryAllByRole("tab");
const key = (code: string, mods: Partial<KeyboardEventInit> = {}, type = "keydown") =>
  new KeyboardEvent(type, { code, ctrlKey: true, shiftKey: true, ...mods });

beforeEach(() => {
  askMock.mockReset();
  typed.length = 0;
  stub.ready = true;
});

afterEach(() => vi.restoreAllMocks());

describe("new session menu", () => {
  it("opens under the + button, kept inside the pane", async () => {
    const rects = new Map<string, Partial<DOMRect>>([
      ["sessions", { left: 100, width: 900 }],
      ["new", { left: 700 }],
      ["menu", { width: 260 }],
    ]);
    const rect = vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (
      this: HTMLElement,
    ) {
      const key = [...rects.keys()].find((k) => this.classList.contains(k));
      return { left: 0, width: 0, ...(key && rects.get(key)) } as DOMRect;
    });
    try {
      setup();
      await fireEvent.click(screen.getByTitle("New session"));
      const menu = () => screen.getByRole("menu", { name: "New session menu" });
      expect(menu().style.left).toBe("600px");
      // Near the pane's right edge it moves left to stay inside.
      await fireEvent.click(screen.getByTitle("New session"));
      rects.set("new", { left: 950 });
      await fireEvent.click(screen.getByTitle("New session"));
      expect(menu().style.left).toBe(`${900 - 260 - 8}px`);
    } finally {
      rect.mockRestore();
    }
  });

  it("lists only enabled profiles and opens the chosen one", async () => {
    const { store } = setup();
    await fireEvent.click(screen.getByTitle("New session"));
    const menu = screen.getByRole("menu", { name: "New session menu" });
    const items = within(menu)
      .getAllByRole("menuitem")
      .map((b) => b.textContent!.replace(/\s+/g, " ").trim());
    expect(items).toEqual([
      "Claude claude Ctrl+Shift+T",
      "Shell shell",
      "Settings… Ctrl+Shift+,",
      "Keyboard shortcuts",
    ]);
    expect(
      within(menu)
        .getAllByRole("img")
        .map((i) => i.getAttribute("aria-label")),
    ).toEqual(["Claude Code", "Shell"]);
    await fireEvent.click(within(menu).getByText("Shell"));
    expect(screen.queryByRole("menu", { name: "New session menu" })).toBeNull();
    expect(store.visible.map((s) => s.profile.name)).toEqual(["Shell"]);
    expect(tabs()).toHaveLength(1);
    expect(screen.getByTestId(`terminal-${store.active}`).dataset.command).toBe("");
  });

  it("offers to enable profiles when none are enabled", async () => {
    const { onsettings } = setup([]);
    await fireEvent.click(screen.getByTitle("New session"));
    const menu = screen.getByRole("menu", { name: "New session menu" });
    expect(within(menu).getByText("No session profiles are enabled yet.")).toBeTruthy();
    await fireEvent.click(within(menu).getByText("Enable profiles…"));
    expect(onsettings).toHaveBeenCalledWith("sessions");
    expect(screen.queryByRole("menu", { name: "New session menu" })).toBeNull();
  });

  it("opens the shortcut overview from the menu", async () => {
    const { onsettings } = setup();
    await fireEvent.click(screen.getByTitle("New session"));
    await fireEvent.click(
      within(screen.getByRole("menu", { name: "New session menu" })).getByText("Keyboard shortcuts"),
    );
    expect(onsettings).toHaveBeenCalledWith("shortcuts");
  });

  it("opens settings from the menu and closes on outside clicks", async () => {
    const { onsettings } = setup();
    const plus = screen.getByTitle("New session");
    await fireEvent.click(plus);
    expect(plus.getAttribute("aria-expanded")).toBe("true");
    await fireEvent.click(document.body);
    expect(screen.queryByRole("menu", { name: "New session menu" })).toBeNull();
    await fireEvent.click(plus);
    const menu = screen.getByRole("menu", { name: "New session menu" });
    await fireEvent.click(within(menu).getByText("Settings…"));
    expect(onsettings).toHaveBeenCalledWith();
  });

  it("shows the same list as the + menu in an empty folder", async () => {
    const { store, onsettings } = setup(["shell", "claude"]);
    const card = () => screen.queryByRole("menu", { name: "New session" });
    const items = within(card()!)
      .getAllByRole("menuitem")
      .map((b) => b.textContent!.replace(/\s+/g, " ").trim());
    expect(items).toEqual([
      "Claude claude Ctrl+Shift+T",
      "Shell shell",
      "Settings… Ctrl+Shift+,",
      "Keyboard shortcuts",
    ]);
    await fireEvent.click(within(card()!).getByText("Settings…"));
    expect(onsettings).toHaveBeenCalledWith();
    await fireEvent.click(within(card()!).getByText("Shell"));
    expect(store.visible.map((s) => s.profile.name)).toEqual(["Shell"]);
    expect(card()).toBeNull();
  });

  it("the empty-state enable button opens the sessions section", async () => {
    const { onsettings } = setup([]);
    const card = screen.getByRole("menu", { name: "New session" });
    expect(within(card).getByText("No session profiles are enabled yet.")).toBeTruthy();
    await fireEvent.click(within(card).getByText("Enable profiles…"));
    expect(onsettings).toHaveBeenCalledWith("sessions");
  });
});

describe("tabs", () => {
  it("renames on double-click: Enter commits, Escape cancels, empty restores the automatic title", async () => {
    const { store, profile } = setup();
    const s = store.add(profile("claude"), "/r");
    await tick();
    const tab = tabs()[0];

    await fireEvent.dblClick(tab);
    let input = screen.getByLabelText<HTMLInputElement>("Session name");
    expect(input.value).toBe("Claude");
    await fireEvent.input(input, { target: { value: "  refactor " } });
    await fireEvent.keyDown(input, { key: "Enter" });
    expect(s.name).toBe("refactor");
    expect(screen.queryByLabelText("Session name")).toBeNull();
    expect(tab.textContent).toContain("refactor");

    await fireEvent.dblClick(tab);
    input = screen.getByLabelText<HTMLInputElement>("Session name");
    await fireEvent.input(input, { target: { value: "other" } });
    await fireEvent.keyDown(input, { key: "Escape" });
    expect(s.name).toBe("refactor");

    s.title = "⠋ Thinking";
    await fireEvent.dblClick(tab);
    input = screen.getByLabelText<HTMLInputElement>("Session name");
    await fireEvent.input(input, { target: { value: "   " } });
    await fireEvent.keyDown(input, { key: "Enter" });
    expect(s.name).toBe("");
    expect(tab.querySelector(".label")!.textContent).toBe("Thinking");
  });

  it("commits a rename on blur", async () => {
    const { store, profile } = setup();
    const s = store.add(profile("shell"), "/r");
    await tick();
    await fireEvent.dblClick(tabs()[0]);
    const input = screen.getByLabelText<HTMLInputElement>("Session name");
    await fireEvent.input(input, { target: { value: "logs" } });
    await fireEvent.blur(input);
    expect(s.name).toBe("logs");
  });

  it("asks before closing a running agent, but not a shell, dormant or exited tab", async () => {
    const { store, profile } = setup();
    const agent = store.add(profile("claude"), "/r");
    const sh = store.add(profile("shell"), "/r");
    const dormant = store.add(profile("claude"), "/r", { started: false });
    const done = store.add(profile("claude"), "/r");
    store.exited(done.key);
    await tick();
    const closeOf = (i: number) => within(tabs()[i]).getByTitle("Close");

    await fireEvent.click(closeOf(1)); // shell
    await vi.waitFor(() => expect(store.find(sh.key)).toBeUndefined());
    await fireEvent.click(closeOf(1)); // dormant agent
    await vi.waitFor(() => expect(store.find(dormant.key)).toBeUndefined());
    await fireEvent.click(closeOf(1)); // exited agent
    await vi.waitFor(() => expect(store.find(done.key)).toBeUndefined());
    expect(askMock).not.toHaveBeenCalled();

    askMock.mockResolvedValueOnce(false);
    await fireEvent.click(closeOf(0));
    await vi.waitFor(() => expect(askMock).toHaveBeenCalledOnce());
    expect(askMock.mock.calls[0][0]).toBe('Close "Claude"? Claude will be stopped.');
    expect(store.find(agent.key)).toBeDefined();

    askMock.mockResolvedValueOnce(true);
    await fireEvent(tabs()[0], new MouseEvent("auxclick", { button: 1, bubbles: true }));
    await vi.waitFor(() => expect(store.find(agent.key)).toBeUndefined());
    expect(askMock).toHaveBeenCalledTimes(2);
  });

  it("activates a tab on click (pointer down/up without moving) and on Enter", async () => {
    const { store, profile } = setup();
    const a = store.add(profile("shell"), "/r");
    const b = store.add(profile("shell"), "/r", { started: false });
    await tick();
    expect(store.active).toBe(a.key);
    const tab = tabs()[1];
    expect(tab.title).toContain("Not started (restored)");
    await fireEvent.pointerDown(tab, { button: 0, pointerId: 1, clientX: 10 });
    await fireEvent.pointerMove(tab, { pointerId: 1, clientX: 12 });
    await fireEvent.pointerUp(tab, { pointerId: 1, clientX: 12 });
    expect(store.active).toBe(b.key);
    expect(b.started).toBe(true);
    expect(tabs()[1].getAttribute("aria-selected")).toBe("true");
    await fireEvent.keyDown(tabs()[0], { key: "Enter" });
    expect(store.active).toBe(a.key);
    // Right button doesn't start a drag.
    await fireEvent.pointerDown(tabs()[1], { button: 2, pointerId: 1 });
    await fireEvent.pointerUp(tabs()[1], { pointerId: 1 });
    expect(store.active).toBe(a.key);
  });

  it("reorders by dragging and doesn't activate after a drag", async () => {
    const { store, profile } = setup();
    const a = store.add(profile("shell"), "/r");
    const b = store.add(profile("shell"), "/r");
    const c = store.add(profile("shell"), "/r");
    await tick();
    // happy-dom does no layout; give the tabs 100px-wide rects side by side.
    const rects = [0, 100, 200].map((left) => ({ left, width: 100 }) as DOMRect);
    tabs().forEach((t, i) => vi.spyOn(t, "getBoundingClientRect").mockReturnValue(rects[i]));
    const tab = tabs()[0];
    await fireEvent.pointerDown(tab, { button: 0, pointerId: 1, clientX: 50 });
    await fireEvent.pointerMove(tab, { pointerId: 1, clientX: 160 });
    expect(tab.classList.contains("dragging")).toBe(true);
    await fireEvent.pointerUp(tab, { pointerId: 1, clientX: 160 });
    expect(store.visible.map((s) => s.key)).toEqual([b.key, a.key, c.key]);
    expect(store.active).toBe(c.key);

    // A cancelled pointer ends the drag without activating.
    await fireEvent.pointerDown(tabs()[0], { button: 0, pointerId: 2, clientX: 0 });
    await fireEvent.pointerCancel(tabs()[0], { pointerId: 2 });
    await fireEvent.pointerUp(tabs()[0], { pointerId: 2 });
    expect(store.active).toBe(c.key);

    // Pressing on the close button never starts a drag.
    await fireEvent.pointerDown(within(tabs()[0]).getByTitle("Close"), { button: 0, pointerId: 3 });
    await fireEvent.pointerUp(tabs()[0], { pointerId: 3 });
    expect(store.active).toBe(c.key);
  });

  it("describes status in the tooltip", async () => {
    const { store, profile } = setup();
    const s = store.add(profile("claude"), "/r");
    store.add(profile("shell"), "/r");
    store.notify(s.key, "Allow edit?", 0);
    store.progress(s.key, true, 1);
    await tick();
    const title = tabs()[0].title;
    expect(title).toContain("Working: Allow edit? · status reported by the program");
    expect(title).toContain("(Ctrl+Shift+1)");
    expect(tabs()[1].title).toContain("Idle · status guessed from output");
    expect(tabs()[1].title).toContain("— shell (Ctrl+Shift+2)");
  });

  it("wires terminal callbacks to the store", async () => {
    const { store, profile } = setup();
    const s = store.add(profile("claude"), "/r", { resume: true });
    const bg = store.add(profile("shell"), "/r");
    await tick();
    const term = mounted.get(s.key)!;
    expect(term.command).toBe(profile("claude").resume);
    expect(term.active).toBe(false);
    expect(mounted.get(bg.key)!.active).toBe(true);
    term.ontitle!("✳ Planning");
    await tick();
    expect(tabs()[0].querySelector(".label")!.textContent).toBe("Planning");
    const now = vi.spyOn(performance, "now");
    now.mockReturnValue(0);
    term.onoutput!();
    expect(s.lastOutput).toBe(0);
    now.mockReturnValue(BUSY_MS);
    term.onoutput!();
    now.mockRestore();
    expect(s.status).toBe("busy");
    term.onsignal!({ kind: "progress", busy: false, error: false });
    expect(s.source).toBe("agent");
    expect(s.status).toBe("attention");
    term.onsignal!({ kind: "notify", message: "Question" });
    expect(s.message).toBe("Question");
    term.onexit!();
    expect(s.status).toBe("exited");
  });

  it("keeps other folders' sessions mounted but hidden", async () => {
    const { store, profile } = setup();
    const a = store.add(profile("shell"), "/r");
    store.setCurrent("/other");
    store.add(profile("shell"), "/other");
    await tick();
    expect(tabs()).toHaveLength(1);
    expect(screen.getByTestId(`terminal-${a.key}`).parentElement!.classList.contains("hidden")).toBe(true);
  });

  it("moves inactive panes off-screen, inert and aria-hidden, and shows the active one", async () => {
    const { store, profile } = setup();
    const a = store.add(profile("shell"), "/r");
    const b = store.add(profile("shell"), "/r");
    await tick();
    const paneOf = (key: number) => screen.getByTestId(`terminal-${key}`).parentElement!;
    const state = (key: number) => {
      const pane = paneOf(key);
      return {
        hidden: pane.classList.contains("hidden"),
        inert: pane.hasAttribute("inert"),
        ariaHidden: pane.getAttribute("aria-hidden"),
        active: screen.getByTestId(`terminal-${key}`).dataset.active,
      };
    };
    expect(state(b.key)).toEqual({ hidden: false, inert: false, ariaHidden: null, active: "true" });
    expect(state(a.key)).toEqual({ hidden: true, inert: true, ariaHidden: "true", active: "false" });
    store.activate(a.key);
    await tick();
    expect(state(a.key)).toEqual({ hidden: false, inert: false, ariaHidden: null, active: "true" });
    expect(state(b.key)).toEqual({ hidden: true, inert: true, ariaHidden: "true", active: "false" });
  });
});

describe("tab numbers", () => {
  const nums = () => tabs().map((t) => t.querySelector(".num")?.textContent ?? null);

  it("numbers the first nine tabs and leaves the rest unnumbered", async () => {
    const { store, profile } = setup();
    for (let i = 0; i < 11; i++) store.add(profile("shell"), "/r");
    await tick();
    expect(nums()).toEqual(["1", "2", "3", "4", "5", "6", "7", "8", "9", null, null]);
  });

  it("shows no number without tabs and 1 for a single tab", async () => {
    const { store, profile } = setup();
    await tick();
    expect(nums()).toEqual([]);
    store.add(profile("claude"), "/r");
    await tick();
    expect(nums()).toEqual(["1"]);
  });

  it("puts the number first in the tab, before the status dot and label", async () => {
    const { store, profile } = setup();
    store.add(profile("claude"), "/r");
    await tick();
    const first = tabs()[0].firstElementChild!;
    expect(first.classList.contains("num")).toBe(true);
    expect(first.nextElementSibling!.classList.contains("dot")).toBe(true);
    // Decorative: the tab's name stays the label, the tooltip names the shortcut.
    expect(first.getAttribute("aria-hidden")).toBe("true");
  });

  it("renumbers after closing a tab", async () => {
    const { store, profile } = setup();
    const [a, b, c] = [0, 1, 2].map(() => store.add(profile("shell"), "/r"));
    await tick();
    await fireEvent.click(within(tabs()[0]).getByTitle("Close"));
    await vi.waitFor(() => expect(store.find(a.key)).toBeUndefined());
    expect(nums()).toEqual(["1", "2"]);
    expect(store.visible.map((s) => s.key)).toEqual([b.key, c.key]);
  });

  it("renumbers after dragging a tab to a new place", async () => {
    const { store, profile } = setup();
    const keys = [0, 1, 2].map(() => store.add(profile("shell"), "/r").key);
    for (const [i, k] of keys.entries()) store.find(k)!.title = `t${i}`;
    await tick();
    const rects = [0, 100, 200].map((left) => ({ left, width: 100 }) as DOMRect);
    tabs().forEach((t, i) => vi.spyOn(t, "getBoundingClientRect").mockReturnValue(rects[i]));
    await fireEvent.pointerDown(tabs()[0], { button: 0, pointerId: 1, clientX: 50 });
    await fireEvent.pointerMove(tabs()[0], { pointerId: 1, clientX: 260 });
    await fireEvent.pointerUp(tabs()[0], { pointerId: 1, clientX: 260 });
    const shown = tabs().map((t) => [t.querySelector(".num")!.textContent, t.querySelector(".label")!.textContent]);
    expect(shown).toEqual([
      ["1", "t1"],
      ["2", "t2"],
      ["3", "t0"],
    ]);
  });

  it("numbers dormant (restored) and exited tabs too", async () => {
    const { store, profile } = setup();
    store.add(profile("claude"), "/r", { started: false });
    const done = store.add(profile("shell"), "/r");
    store.exited(done.key);
    await tick();
    expect(nums()).toEqual(["1", "2"]);
  });

  it("numbers each folder's tabs from 1", async () => {
    const { store, profile } = setup();
    store.add(profile("shell"), "/r");
    store.add(profile("shell"), "/r");
    store.setCurrent("/other");
    store.add(profile("shell"), "/other");
    await tick();
    expect(nums()).toEqual(["1"]);
    store.setCurrent("/r");
    await tick();
    expect(nums()).toEqual(["1", "2"]);
  });

  it("the shortcut for a number activates the tab showing it", async () => {
    const { store, profile, component } = setup();
    for (let i = 0; i < 10; i++) store.add(profile("shell"), "/r").title = `t${i}`;
    await tick();
    for (const n of [1, 4, 9]) {
      component.onKey(key(`Digit${n}`));
      await tick();
      const active = tabs().find((t) => t.getAttribute("aria-selected") === "true")!;
      expect(active.querySelector(".num")!.textContent).toBe(String(n));
      expect(active.title).toContain(`(Ctrl+Shift+${n})`);
    }
    // The tenth tab has no number and no shortcut.
    expect(tabs()[9].title).not.toMatch(/\(Ctrl\+Shift\+\d+\)/);
  });
});

describe("terminal theme", () => {
  afterEach(() => appearance.set("system"));

  it("gives every terminal the current theme's colours and follows changes", async () => {
    const { store, profile } = setup();
    const a = store.add(profile("shell"), "/r");
    store.setCurrent("/other");
    const b = store.add(profile("shell"), "/other");
    appearance.set("nord");
    await tick();
    const nord = themeById("nord")!.terminal;
    expect(mounted.get(a.key)!.theme).toEqual(nord);
    expect(mounted.get(b.key)!.theme).toEqual(nord);
    appearance.set("paper");
    await tick();
    expect(mounted.get(a.key)!.theme).toEqual(themeById("paper")!.terminal);
    expect(mounted.get(b.key)!.theme).toEqual(themeById("paper")!.terminal);
  });

  it("gives each terminal its own tab's id", async () => {
    const { store, profile } = setup();
    const a = store.add(profile("shell"), "/r");
    const b = store.add(profile("shell"), "/r");
    await tick();
    expect(mounted.get(a.key)!.tabId).toBe(a.tabId);
    expect(mounted.get(b.key)!.tabId).toBe(b.tabId);
    expect(a.tabId).not.toBe(b.tabId);
  });

  it("marks sandboxed tabs and their panes, and passes the sandbox to the terminal", async () => {
    const { store, profile } = setup();
    const run = { provider: "sbx" as const, agent: "codex", args: ["-m", "x"], resumeArgs: ["resume", "--last"] };
    const boxed = store.add({ ...profile("claude"), sandbox: run }, "/r");
    const plain = store.add(profile("shell"), "/r");
    await tick();
    const [tabA, tabB] = tabs();
    expect(tabA.classList.contains("sandboxed")).toBe(true);
    expect(tabA.title).toContain("Runs in Docker Sandbox orangery-");
    expect(tabB.classList.contains("sandboxed")).toBe(false);
    boxed.allowedHosts.push("registry.opentofu.org");
    await tick();
    expect(tabA.querySelector(".extra-hosts")?.textContent).toBe("+1");
    expect(tabA.title).toContain("Hosts: registry.opentofu.org (this tab)");
    const paneOf = (key: number) => screen.getByTestId(`terminal-${key}`).parentElement!;
    expect(paneOf(boxed.key).classList.contains("sandboxed")).toBe(true);
    expect(paneOf(boxed.key).querySelector(".sandbox-label")!.textContent!.trim()).toBe(
      "Docker Sandbox · registry.opentofu.org (tab)",
    );
    expect(paneOf(plain.key).classList.contains("sandboxed")).toBe(false);
    expect(mounted.get(boxed.key)!.sandbox).toEqual({
      provider: "sbx",
      agent: "codex",
      args: ["-m", "x"],
      aws: null,
      error: undefined,
    });
    expect(mounted.get(plain.key)!.sandbox).toBeNull();
  });

  it("a restored tab only gets the AWS profiles its profile still lists", async () => {
    const { store, settings, profile } = setup();
    const aws = {
      profiles: [
        { profile: "dev", region: "eu-central-1" },
        { profile: "prod", region: "eu-central-1" },
      ],
      default: "prod",
    };
    const run = { provider: "sbx" as const, agent: "claude", args: [], resumeArgs: ["--continue"], aws };
    // The profile has since dropped prod.
    profile("claude").awsProfiles = [{ profile: "dev", region: "eu-central-1" }];
    const s = store.add({ ...profile("claude"), sandbox: run }, "/r", { started: false, resume: true });
    store.activate(s.key);
    await tick();
    expect(mounted.get(s.key)!.sandbox).toMatchObject({
      aws: { profiles: [{ profile: "dev", region: "eu-central-1" }], default: "dev" },
    });
    // Deleting the profile revokes AWS altogether.
    settings.profiles = settings.profiles.filter((p) => p.id !== "claude");
    const t = store.add({ ...s.profile }, "/r", { started: false, resume: true });
    store.activate(t.key);
    await tick();
    expect(mounted.get(t.key)!.sandbox).toMatchObject({ aws: null });
  });

  it("restored sandboxed tabs start with the resume arguments", async () => {
    const { store, profile } = setup();
    const run = { provider: "sbx" as const, agent: "claude", args: [], resumeArgs: ["--continue"] };
    const s = store.add({ ...profile("claude"), sandbox: run }, "/r", { started: false, resume: true });
    store.activate(s.key);
    await tick();
    expect(mounted.get(s.key)!.sandbox).toMatchObject({ agent: "claude", args: ["--continue"] });
  });

  it("closing a sandboxed tab asks, then removes its sandbox", async () => {
    const { store, profile } = setup();
    const removed: unknown[] = [];
    const { mockIPC, clearMocks } = await import("@tauri-apps/api/mocks");
    mockIPC((cmd, args) => {
      if (cmd === "sandbox_remove") removed.push(args);
    });
    const run = { provider: "sbx" as const, agent: "claude", args: [], resumeArgs: [] };
    const s = store.add({ ...profile("claude"), sandbox: run }, "/r");
    await tick();
    askMock.mockResolvedValueOnce(true);
    await fireEvent.click(within(tabs()[0]).getByTitle("Close"));
    await vi.waitFor(() => expect(store.find(s.key)).toBeUndefined());
    expect(askMock.mock.calls[0][0]).toBe('Close "Claude"? Claude will be stopped and its sandbox removed.');
    await vi.waitFor(() => expect(removed).toEqual([{ provider: "sbx", name: `orangery-${s.tabId}` }]));
    clearMocks();
  });

  it("passes the terminal font size, not the interface scale", async () => {
    const { store, profile, settings } = setup();
    const s = store.add(profile("shell"), "/r");
    settings.uiScale = 150;
    settings.terminalFontSize = 15;
    await tick();
    expect(mounted.get(s.key)!.fontSize).toBe(15);
  });
});

describe("send and activeSession", () => {
  it("only types into a started, running session", async () => {
    const { store, profile, component } = setup();
    expect(component.send("@a.ts")).toBeNull();
    expect(component.activeSession()).toBeNull();
    const s = store.add(profile("claude"), "/r", { started: false });
    await tick();
    expect(component.send("@a.ts")).toBeNull();
    store.activate(s.key);
    await tick();
    expect(component.activeSession()).toBe(s);
    expect(component.send("@a.ts")).toBe("Claude");
    expect(typed).toEqual([[s.key, "@a.ts"]]);
    stub.ready = false;
    expect(component.send("@b.ts")).toBeNull();
    store.exited(s.key);
    expect(component.send("@a.ts")).toBeNull();
    expect(component.activeSession()).toBeNull();
  });

  it("add() opens a profile in the current folder", async () => {
    const { store, profile, component } = setup();
    component.add(profile("shell"));
    await tick();
    expect(store.visible).toHaveLength(1);
    expect(store.visible[0].folder).toBe("/r");
  });
});

describe("shortcuts", () => {
  it("lets the app's ⌘E (edit) and ⌘N (new file) through the terminal", () => {
    const { component } = setup();
    expect(component.isShortcut(key("KeyE"))).toBe(true);
    expect(component.isShortcut(key("KeyN"))).toBe(true);
    // ...but Sessions itself doesn't handle them: App does.
    expect(component.onKey(key("KeyE"))).toBe(false);
    expect(component.onKey(key("KeyN"))).toBe(false);
  });

  it("recognises Ctrl+Shift shortcuts off macOS", () => {
    const { component } = setup();
    expect(component.isShortcut(key("KeyT"))).toBe(true);
    expect(component.isShortcut(key("Digit9"))).toBe(true);
    expect(component.isShortcut(key("Comma"))).toBe(true);
    expect(component.isShortcut(key("Digit0"))).toBe(false);
    expect(component.isShortcut(key("KeyX"))).toBe(false);
    expect(component.isShortcut(key("KeyT", { shiftKey: false }))).toBe(false);
    expect(component.isShortcut(key("KeyT", {}, "keyup"))).toBe(false);
  });

  it("uses Cmd on macOS and has no Comma shortcut there", () => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (Macintosh; Intel Mac OS X)");
    const { component } = setup();
    const cmd = (code: string, mods: Partial<KeyboardEventInit> = {}) =>
      key(code, { ctrlKey: false, shiftKey: false, metaKey: true, ...mods });
    expect(component.isShortcut(cmd("KeyT"))).toBe(true);
    expect(component.isShortcut(cmd("KeyL"))).toBe(true);
    expect(component.isShortcut(cmd("KeyT", { ctrlKey: true }))).toBe(false);
    expect(component.isShortcut(cmd("Comma"))).toBe(false);
    expect(component.isShortcut(key("KeyT"))).toBe(false);
  });

  it("onKey opens the first enabled profile, settings, or a tab by number", async () => {
    const { store, component, onsettings } = setup(["shell", "claude"]);
    expect(component.onKey(key("KeyT"))).toBe(true);
    expect(store.visible.map((s) => s.profile.name)).toEqual(["Claude"]);
    component.onKey(key("KeyT"));
    await tick();
    expect(store.active).toBe(store.visible[1].key);
    expect(component.onKey(key("Digit1"))).toBe(true);
    expect(store.active).toBe(store.visible[0].key);
    expect(component.onKey(key("Digit9"))).toBe(true);
    expect(store.active).toBe(store.visible[0].key);
    expect(component.onKey(key("Comma"))).toBe(true);
    expect(onsettings).toHaveBeenCalledWith();
    // App-level shortcuts handled elsewhere (open, browse, ...).
    expect(component.onKey(key("KeyO"))).toBe(false);
    expect(component.onKey(key("KeyX"))).toBe(false);
  });

  it("onKey opens the menu when no profile is enabled", async () => {
    const { component } = setup([]);
    const e = new KeyboardEvent("keydown", { code: "KeyT", ctrlKey: true, shiftKey: true, cancelable: true });
    expect(component.onKey(e)).toBe(true);
    expect(e.defaultPrevented).toBe(true);
    await tick();
    expect(screen.getByRole("menu", { name: "New session menu" })).toBeTruthy();
  });
});

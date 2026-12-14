// @vitest-environment happy-dom
import { fireEvent, render, screen, within } from "@testing-library/svelte";
import { tick } from "svelte";
import { describe, expect, it, vi } from "vitest";
import { BUSY_MS, SessionStore } from "./session-store.svelte";
import Workspaces from "./Workspaces.svelte";

const shell = { name: "Shell", command: "", resume: "" };

function setup(root: string | null, build: (store: SessionStore) => void = () => {}) {
  const store = new SessionStore();
  store.setCurrent(root);
  build(store);
  const onswitch = vi.fn();
  const onopen = vi.fn();
  const r = render(Workspaces, { store, root, onswitch, onopen });
  const button = () => document.querySelector<HTMLButtonElement>('button[aria-haspopup="menu"]')!;
  const items = () =>
    within(screen.getByRole("menu"))
      .getAllByRole("menuitem")
      .map((b) => b.textContent!.replace(/\s+/g, " ").trim());
  return { store, onswitch, onopen, button, items, ...r };
}

describe("Workspaces", () => {
  it("shows the open folder's name, or a placeholder", () => {
    setup("/home/me/orangery");
    expect(screen.getByText("orangery")).toBeTruthy();
    expect(screen.getByRole("button").title).toBe("/home/me/orangery\nSwitch folder");
  });

  it("shows 'No folder' without a root", () => {
    setup(null);
    expect(screen.getByText("No folder")).toBeTruthy();
    expect(screen.getByRole("button").title).toBe("Open or switch folder");
  });

  it("lists folders with session summaries and recents that aren't workspaces", async () => {
    const { button, items } = setup("/w/app", (store) => {
      store.setCurrent("/w/old");
      store.setCurrent("/w/api");
      const a = store.add(shell, "/w/api");
      const b = store.add(shell, "/w/api");
      store.add(shell, "/w/api");
      store.add(shell, null); // home sessions aren't a folder
      store.setCurrent("/w/app");
      store.output(a.key, 0);
      store.output(a.key, BUSY_MS);
      store.notify(b.key, "", 0);
    });
    await fireEvent.click(button());
    expect(items()).toEqual([
      "app no sessions",
      "api 3 sessions · 1 working · 1 needs you",
      "old",
      "Open folder…",
    ]);
    const menu = screen.getByRole("menu");
    expect(within(menu).getByTitle("/w/app").classList.contains("on")).toBe(true);
    const dot = within(menu).getByTitle("/w/api").querySelector(".dot")!;
    expect(dot.classList.contains("busy")).toBe(true);
    expect(dot.classList.contains("attention")).toBe(true);
  });

  it("pluralises the summary", async () => {
    const { button, items } = setup("/w/app", (store) => {
      const ss = [store.add(shell, "/w/app"), store.add(shell, "/w/b")];
      store.add(shell, "/w/b");
      store.setWindowFocused(false);
      for (const s of ss) store.notify(s.key, "", 0);
      store.notify(store.list[2].key, "", 0);
    });
    await fireEvent.click(button());
    expect(items().slice(0, 2)).toEqual(["app 1 session · 1 needs you", "b 2 sessions · 2 need you"]);
  });

  it("switches folders, but not to the current one", async () => {
    const { button, onswitch } = setup("/w/app", (store) => {
      store.setCurrent("/w/other");
      store.setCurrent("/w/app");
    });
    await fireEvent.click(button());
    await fireEvent.click(screen.getByTitle("/w/app"));
    expect(onswitch).not.toHaveBeenCalled();
    expect(screen.queryByRole("menu")).toBeNull();
    await fireEvent.click(button());
    await fireEvent.click(screen.getByTitle("/w/other"));
    expect(onswitch).toHaveBeenCalledWith("/w/other");
  });

  it("opens a folder picker and closes on outside clicks", async () => {
    const { button, onopen } = setup(null);
    await fireEvent.click(button());
    expect(button().getAttribute("aria-expanded")).toBe("true");
    await fireEvent.click(document.body);
    expect(screen.queryByRole("menu")).toBeNull();
    await fireEvent.click(button());
    await fireEvent.click(screen.getByText("Open folder…"));
    expect(onopen).toHaveBeenCalledOnce();
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("flags other folders that need attention", async () => {
    const { store } = setup("/w/app", (s) => {
      s.add(shell, "/w/app");
      s.add(shell, "/w/b");
      s.add(shell, "/w/c");
    });
    const flag = () => document.querySelector(".flag");
    expect(flag()).toBeNull();
    // Attention in the current folder doesn't count.
    store.setWindowFocused(false);
    store.notify(store.list[0].key, "", 0);
    await tick();
    expect(flag()).toBeNull();
    store.notify(store.list[1].key, "", 0);
    await tick();
    expect(flag()!.getAttribute("title")).toBe("1 other folder needs you");
    store.notify(store.list[2].key, "", 0);
    await tick();
    expect(flag()!.getAttribute("title")).toBe("2 other folders need you");
  });

  it("opens a new window from the menu, when offered", async () => {
    const store = new SessionStore();
    store.setCurrent("/w/app");
    const onnewwindow = vi.fn();
    render(Workspaces, { store, root: "/w/app", onswitch: vi.fn(), onopen: vi.fn(), onnewwindow });
    await fireEvent.click(document.querySelector<HTMLButtonElement>('button[aria-haspopup="menu"]')!);
    await fireEvent.click(within(screen.getByRole("menu")).getByText("New window"));
    expect(onnewwindow).toHaveBeenCalledOnce();
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("has no New window item without the callback", async () => {
    const { button } = setup("/w/app");
    await fireEvent.click(button());
    expect(within(screen.getByRole("menu")).queryByText("New window")).toBeNull();
  });
});

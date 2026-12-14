// @vitest-environment happy-dom
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { fireEvent, render, screen, within } from "@testing-library/svelte";
import { tick } from "svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { SessionStore } from "./session-store.svelte";
import type { Worktree } from "./worktree-list";
import Worktrees from "./Worktrees.svelte";

const events = vi.hoisted(() => ({ handlers: [] as (() => void)[], unlistened: 0 }));
vi.mock("@tauri-apps/api/event", () => ({
  listen: (name: string, f: () => void) => {
    if (name === "git-changed") events.handlers.push(f);
    return Promise.resolve(() => events.unlistened++);
  },
}));

const shell = { name: "Shell", command: "", resume: "" };

/** Lets the mocked IPC answer arrive and the component re-render. */
const settle = async () => {
  await new Promise((r) => setTimeout(r, 0));
  await tick();
};

const LIST: Worktree[] = [
  { path: "/w/repo", branch: "main", main: true },
  { path: "/w/repo-auth", branch: "feat/auth", main: false },
  { path: "/w/repo-docs", branch: "docs", main: false },
  { path: "/w/repo-old", branch: null, main: false },
];

let worktrees: Worktree[] | string;
let calls: number;

beforeEach(() => {
  worktrees = LIST;
  calls = 0;
  events.handlers.length = 0;
  events.unlistened = 0;
  mockIPC((cmd) => {
    if (cmd !== "git_worktrees") return;
    calls++;
    if (typeof worktrees === "string") throw worktrees;
    return worktrees;
  });
});

afterEach(() => {
  clearMocks();
  vi.useRealTimers();
});

async function setup(root: string | null = "/w/repo", build: (store: SessionStore) => void = () => {}) {
  const store = new SessionStore();
  store.setCurrent(root);
  build(store);
  const onswitch = vi.fn();
  const r = render(Worktrees, { store, root, onswitch });
  await vi.waitFor(() => expect(calls).toBeGreaterThan(0));
  await settle();
  const button = () => screen.queryByRole<HTMLButtonElement>("button", { name: /./ });
  const openMenu = async () => {
    await fireEvent.click(document.querySelector<HTMLButtonElement>('button[aria-haspopup="menu"]')!);
    await tick();
  };
  const items = () => within(screen.getByRole("menu")).getAllByRole("menuitem");
  const texts = () => items().map((b) => b.textContent!.replace(/\s+/g, " ").trim());
  return { store, onswitch, button, openMenu, items, texts, ...r };
}

describe("Worktrees", () => {
  it("shows the open worktree's branch", async () => {
    await setup("/w/repo-auth");
    const b = document.querySelector<HTMLButtonElement>('button[aria-haspopup="menu"]')!;
    expect(b.textContent).toContain("feat/auth");
    expect(b.title).toBe("/w/repo-auth\nSwitch worktree");
  });

  it("is hidden when the repository has a single worktree", async () => {
    worktrees = [LIST[0]];
    await setup();
    expect(document.querySelector(".worktrees")).toBeNull();
  });

  it("is hidden outside git or when listing fails", async () => {
    worktrees = [];
    await setup();
    expect(document.querySelector(".worktrees")).toBeNull();
    worktrees = "no folder open";
    await setup();
    expect(document.querySelector(".worktrees")).toBeNull();
  });

  it("lists nothing and asks nothing without an open folder", async () => {
    const store = new SessionStore();
    render(Worktrees, { store, root: null, onswitch: vi.fn() });
    await tick();
    expect(calls).toBe(0);
    expect(document.querySelector(".worktrees")).toBeNull();
  });

  it("lists every worktree with its folder, marking the main checkout and the open one", async () => {
    const { openMenu, texts, items } = await setup("/w/repo-docs");
    await openMenu();
    expect(texts()).toEqual([
      "main main checkout repo · no sessions",
      "feat/auth repo-auth · no sessions",
      "docs repo-docs · no sessions",
      "detached repo-old · no sessions",
    ]);
    expect(items().map((b) => b.classList.contains("on"))).toEqual([false, false, true, false]);
    expect(items()[1].title).toBe("/w/repo-auth");
  });

  it("puts worktrees with sessions at the top in green, then a divider", async () => {
    const { openMenu, texts, items } = await setup("/w/repo", (store) => {
      store.add(shell, "/w/repo-docs");
      store.add(shell, "/w/repo-docs");
      store.add(shell, "/w/repo-old");
    });
    await openMenu();
    expect(texts()).toEqual([
      "docs repo-docs · 2 sessions",
      "detached repo-old · 1 session",
      "main main checkout repo · no sessions",
      "feat/auth repo-auth · no sessions",
    ]);
    expect(items().map((b) => b.classList.contains("active"))).toEqual([true, true, false, false]);
    expect(items().map((b) => b.querySelector(".dot")!.classList.contains("live"))).toEqual([
      true,
      true,
      false,
      false,
    ]);
    const menu = screen.getByRole("menu");
    const hr = menu.querySelector("hr")!;
    expect(hr.previousElementSibling).toBe(items()[1]);
    expect(menu.querySelectorAll("hr")).toHaveLength(1);
  });

  it("draws no divider when every worktree or none has sessions", async () => {
    const { openMenu } = await setup("/w/repo", (store) => {
      for (const w of LIST) store.add(shell, w.path);
    });
    await openMenu();
    expect(screen.getByRole("menu").querySelector("hr")).toBeNull();
  });

  it("shows working and waiting sessions", async () => {
    const { openMenu, items } = await setup("/w/repo", (store) => {
      const a = store.add(shell, "/w/repo-auth");
      store.add(shell, "/w/repo-auth");
      store.progress(a.key, true, 0);
      const b = store.add(shell, "/w/repo-docs");
      store.notify(b.key, "Allow?", 0);
    });
    await openMenu();
    expect(items()[0].textContent).toContain("2 sessions · 1 working");
    expect(items()[0].querySelector(".dot")!.classList.contains("busy")).toBe(true);
    expect(items()[1].textContent).toContain("1 session · 1 needs you");
    expect(items()[1].querySelector(".dot")!.classList.contains("attention")).toBe(true);
  });

  it("flags other worktrees with sessions next to the button", async () => {
    await setup("/w/repo", (store) => {
      store.add(shell, "/w/repo"); // the open one doesn't count
      store.add(shell, "/w/repo-auth");
      store.add(shell, "/w/repo-docs");
    });
    const badge = document.querySelector<HTMLElement>(".active-count")!;
    expect(badge.textContent!.trim()).toBe("2");
    expect(badge.title).toBe("2 other worktrees have sessions");
    expect(badge.classList.contains("attention")).toBe(false);
  });

  it("turns the flag amber when another worktree needs you", async () => {
    await setup("/w/repo", (store) => {
      const s = store.add(shell, "/w/repo-auth");
      store.notify(s.key, "Question", 0);
    });
    const badge = document.querySelector<HTMLElement>(".active-count")!;
    expect(badge.title).toBe("1 other worktree has sessions");
    expect(badge.classList.contains("attention")).toBe(true);
  });

  it("shows no flag when only the open worktree has sessions", async () => {
    await setup("/w/repo", (store) => store.add(shell, "/w/repo"));
    expect(document.querySelector(".active-count")).toBeNull();
  });

  it("switches to the picked worktree and closes", async () => {
    const { openMenu, items, onswitch } = await setup();
    await openMenu();
    await fireEvent.click(items()[2]);
    expect(onswitch).toHaveBeenCalledWith("/w/repo-docs");
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("does nothing when the open worktree is picked", async () => {
    const { openMenu, items, onswitch } = await setup();
    await openMenu();
    await fireEvent.click(items()[0]);
    expect(onswitch).not.toHaveBeenCalled();
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("closes on outside clicks and toggles from its button", async () => {
    const { openMenu } = await setup();
    await openMenu();
    expect(screen.getByRole("menu")).toBeTruthy();
    await fireEvent.click(document.body);
    expect(screen.queryByRole("menu")).toBeNull();
    await openMenu();
    await openMenu();
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("reloads the list when opened, picking up new worktrees", async () => {
    const { openMenu, texts } = await setup();
    worktrees = [...LIST, { path: "/w/repo-new", branch: "new", main: false }];
    await openMenu();
    await vi.waitFor(() => expect(texts()).toHaveLength(5));
    expect(texts()[4]).toBe("new repo-new · no sessions");
  });

  it("reloads after git changes, debounced", async () => {
    await setup();
    vi.useFakeTimers();
    const before = calls;
    worktrees = [LIST[0]];
    events.handlers.forEach((f) => f());
    events.handlers.forEach((f) => f());
    await vi.advanceTimersByTimeAsync(299);
    expect(calls).toBe(before);
    await vi.advanceTimersByTimeAsync(1);
    expect(calls).toBe(before + 1);
    vi.useRealTimers();
    await vi.waitFor(() => expect(document.querySelector(".worktrees")).toBeNull());
  });

  it("reloads for a new folder and stops listening on unmount", async () => {
    const { rerender, unmount } = await setup();
    const before = calls;
    await rerender({ root: "/w/repo-auth" });
    await vi.waitFor(() => expect(calls).toBe(before + 1));
    await vi.waitFor(() =>
      expect(document.querySelector('button[aria-haspopup="menu"]')!.textContent).toContain("feat/auth"),
    );
    unmount();
    await vi.waitFor(() => expect(events.unlistened).toBe(2));
  });

  it("drops an answer for a folder that is no longer open", async () => {
    let answer!: (w: Worktree[]) => void;
    clearMocks();
    mockIPC((cmd) => (cmd === "git_worktrees" ? new Promise((r) => (answer = r)) : undefined));
    const store = new SessionStore();
    const { rerender } = render(Worktrees, { store, root: "/a", onswitch: vi.fn() });
    await vi.waitFor(() => expect(answer).toBeDefined());
    const stale = answer;
    await rerender({ root: null });
    stale(LIST);
    await tick();
    expect(document.querySelector(".worktrees")).toBeNull();
  });
});

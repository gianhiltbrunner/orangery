// @vitest-environment happy-dom
import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { cleanup, fireEvent, render, screen } from "@testing-library/svelte";
import { tick } from "svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Changes } from "./changes.svelte";
import FileTree from "./FileTree.svelte";
import type { Entry, GitChange } from "./ipc";
import { Reveal } from "./reveal.svelte";
import { fitLimit, tree, TREE_PAGE } from "./tree-state.svelte";

/** A fake folder tree: directory path → its entries. */
let fs: Record<string, Entry[]>;
let failing: Set<string>;
let gitChanges: GitChange[];
let calls: [string, unknown][];

const dir = (path: string): Entry => ({ name: path.split("/").pop()!, path, isDir: true });
const file = (path: string): Entry => ({ name: path.split("/").pop()!, path, isDir: false });

beforeEach(() => {
  fs = {
    "/r": [dir("/r/src"), file("/r/README.md")],
    "/r/src": [dir("/r/src/lib"), file("/r/src/main.ts")],
    "/r/src/lib": [file("/r/src/lib/a.ts")],
  };
  failing = new Set();
  gitChanges = [];
  calls = [];
  mockIPC(
    (cmd, args) => {
      calls.push([cmd, args]);
      if (cmd === "list_dir") {
        const path = (args as { path: string }).path;
        if (failing.has(path)) throw `cannot read ${path}`;
        return structuredClone(fs[path] ?? []);
      }
      if (cmd === "git_status") return gitChanges;
    },
    { shouldMockEvents: true },
  );
  Element.prototype.scrollIntoView = vi.fn();
});

afterEach(async () => {
  vi.useRealTimers();
  // Unmount and let the async unlisten run before the IPC mocks go away.
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

function setup() {
  const changes = new Changes();
  const reveal = new Reveal();
  const onselect = vi.fn();
  const r = render(FileTree, { root: "/r", selected: null, changes, reveal, onselect });
  return { changes, reveal, onselect, ...r };
}

const listed = () => calls.filter(([c]) => c === "list_dir").map(([, a]) => (a as { path: string }).path);
const row = (name: string) => screen.getByText(name).closest("button")!;

describe("FileTree", () => {
  it("lists the root and expands folders lazily, once", async () => {
    const { onselect } = setup();
    await screen.findByText("README.md");
    expect(listed()).toEqual(["/r"]);
    expect(row("src").getAttribute("aria-expanded")).toBe("false");
    await fireEvent.click(row("src"));
    await screen.findByText("main.ts");
    expect(row("src").getAttribute("aria-expanded")).toBe("true");
    await fireEvent.click(row("src"));
    expect(screen.queryByText("main.ts")).toBeNull();
    await fireEvent.click(row("src"));
    await screen.findByText("main.ts");
    expect(listed()).toEqual(["/r", "/r/src"]);
    await fireEvent.click(row("main.ts"));
    expect(onselect).toHaveBeenCalledWith("/r/src/main.ts");
  });

  it("highlights the selected file and indents by depth", async () => {
    const { rerender } = setup();
    await fireEvent.click(await screen.findByText("src"));
    await screen.findByText("main.ts");
    await rerender({ selected: "/r/src/main.ts" });
    expect(row("main.ts").classList.contains("selected")).toBe(true);
    expect(row("main.ts").style.paddingLeft).toBe("20px");
    expect(row("README.md").classList.contains("selected")).toBe(false);
  });

  it("reveal expands every ancestor and scrolls the file into view", async () => {
    const { reveal } = setup();
    await screen.findByText("src");
    reveal.show("/r/src/lib/a.ts");
    const target = await screen.findByText("a.ts");
    expect(listed()).toEqual(["/r", "/r/src", "/r/src/lib"]);
    await vi.waitFor(() => expect(Element.prototype.scrollIntoView).toHaveBeenCalled());
    expect(vi.mocked(Element.prototype.scrollIntoView).mock.contexts).toContain(target.closest("button"));
  });

  it("lets the user collapse a folder after revealing a file inside it", async () => {
    const { reveal } = setup();
    await screen.findByText("src");
    reveal.show("/r/src/lib/a.ts");
    await screen.findByText("a.ts");
    await fireEvent.click(row("src"));
    expect(screen.queryByText("main.ts")).toBeNull();
    expect(row("src").getAttribute("aria-expanded")).toBe("false");
    // Revealing again re-expands.
    reveal.show("/r/src/lib/a.ts");
    await screen.findByText("a.ts");
  });

  it("reloads an open folder when the watcher reports a change in it", async () => {
    const { changes } = setup();
    await fireEvent.click(await screen.findByText("src"));
    await screen.findByText("main.ts");
    fs["/r/src"].push(file("/r/src/new.ts"));
    changes.apply(["/r/src/new.ts"]);
    await screen.findByText("new.ts");
    expect(listed()).toEqual(["/r", "/r/src", "/r/src"]);
  });

  it("drops a closed folder's cache and re-lists on the next open", async () => {
    const { changes } = setup();
    await fireEvent.click(await screen.findByText("src"));
    await screen.findByText("main.ts");
    await fireEvent.click(row("src"));
    fs["/r/src"] = [file("/r/src/other.ts")];
    changes.apply(["/r/src/other.ts"]);
    await tick();
    expect(listed()).toEqual(["/r", "/r/src"]);
    await fireEvent.click(row("src"));
    await screen.findByText("other.ts");
    expect(listed()).toEqual(["/r", "/r/src", "/r/src"]);
  });

  it("reloads the root on changes directly inside it", async () => {
    const { changes } = setup();
    await screen.findByText("README.md");
    fs["/r"].push(file("/r/NEW.md"));
    changes.apply(["/r/NEW.md"]);
    await screen.findByText("NEW.md");
  });

  it("shows errors for the root and for folders", async () => {
    failing.add("/r/src");
    setup();
    await fireEvent.click(await screen.findByText("src"));
    await screen.findByText("cannot read /r/src");
    // Reopening retries, and success clears the error.
    failing.delete("/r/src");
    await fireEvent.click(row("src"));
    await fireEvent.click(row("src"));
    await screen.findByText("main.ts");
    expect(screen.queryByText("cannot read /r/src")).toBeNull();
  });

  it("shows a root listing error", async () => {
    failing.add("/r");
    setup();
    await screen.findByText("cannot read /r");
  });

  it("ignores a listing for a root that is no longer shown", async () => {
    let release!: () => void;
    const gate = new Promise<void>((r) => (release = r));
    mockIPC(
      async (cmd, args) => {
        if (cmd !== "list_dir") return [];
        const path = (args as { path: string }).path;
        if (path === "/r") await gate;
        return path === "/r" ? [file("/r/old.txt")] : [file("/s/new.txt")];
      },
      { shouldMockEvents: true },
    );
    const { rerender } = setup();
    await rerender({ root: "/s" });
    await screen.findByText("new.txt");
    release();
    await new Promise((r) => setTimeout(r, 0));
    expect(screen.queryByText("old.txt")).toBeNull();
  });

  it("keeps the newest root listing when an older, slower one finishes last", async () => {
    let release!: () => void;
    let n = 0;
    mockIPC(
      async (cmd) => {
        if (cmd !== "list_dir") return [];
        if (++n === 1) {
          await new Promise<void>((r) => (release = r));
          return [file("/r/old.md")];
        }
        return [file("/r/new.md")];
      },
      { shouldMockEvents: true },
    );
    const { changes } = setup();
    changes.apply(["/r/new.md"]);
    await screen.findByText("new.md");
    release();
    await new Promise((r) => setTimeout(r, 0));
    expect(screen.queryByText("old.md")).toBeNull();
    expect(screen.getByText("new.md")).toBeTruthy();
  });

  it("ignores an outdated folder listing, also on the error path", async () => {
    const gates: (() => void)[] = [];
    let folderCalls = 0;
    mockIPC(
      async (cmd, args) => {
        if (cmd !== "list_dir") return [];
        const path = (args as { path: string }).path;
        if (path === "/r") return [dir("/r/src")];
        const n = ++folderCalls;
        if (n === 1) {
          await new Promise<void>((r) => gates.push(r));
          throw "stale failure";
        }
        return [file("/r/src/fresh.ts")];
      },
      { shouldMockEvents: true },
    );
    const { changes } = setup();
    await fireEvent.click(await screen.findByText("src"));
    changes.apply(["/r/src/fresh.ts"]);
    await screen.findByText("fresh.ts");
    gates.forEach((g) => g());
    await new Promise((r) => setTimeout(r, 0));
    expect(screen.queryByText("stale failure")).toBeNull();
    expect(screen.getByText("fresh.ts")).toBeTruthy();
  });

  it("renders big folders in pages and pages up to a revealed file", async () => {
    const many = Array.from({ length: TREE_PAGE * 2 + 10 }, (_, i) => file(`/r/big/f${String(i).padStart(4, "0")}`));
    fs["/r"] = [dir("/r/big")];
    fs["/r/big"] = many;
    const { reveal } = setup();
    await fireEvent.click(await screen.findByText("big"));
    await screen.findByText("f0000");
    expect(screen.getByText(`f0${TREE_PAGE - 1}`)).toBeTruthy();
    expect(screen.queryByText(`f0${TREE_PAGE}`)).toBeNull();
    const more = screen.getByText(/Show 500 more/);
    expect(more.textContent).toContain(`(${TREE_PAGE + 10} not shown)`);
    await fireEvent.click(more);
    await screen.findByText(`f0${TREE_PAGE}`);
    expect(screen.getByText(/Show 10 more/)).toBeTruthy();
    reveal.show(`/r/big/f${TREE_PAGE * 2 + 5}`);
    await screen.findByText(`f${TREE_PAGE * 2 + 5}`);
    expect(screen.queryByText(/Show \d+ more/)).toBeNull();
  });

  it("collapses every expanded folder at once and counts expanded ones", async () => {
    setup();
    await fireEvent.click(await screen.findByText("src"));
    await fireEvent.click(await screen.findByText("lib"));
    await screen.findByText("a.ts");
    expect(tree.expanded).toBe(2);
    tree.collapseAll();
    await tick();
    expect(screen.queryByText("main.ts")).toBeNull();
    expect(row("src").getAttribute("aria-expanded")).toBe("false");
    expect(tree.expanded).toBe(0);
    // Reopening shows the inner folder closed too.
    await fireEvent.click(row("src"));
    expect(row("lib").getAttribute("aria-expanded")).toBe("false");
    expect(tree.expanded).toBe(1);
  });

  it("fitLimit grows the page count only to reach a target", () => {
    const list = Array.from({ length: 1200 }, (_, i) => file(`/r/f${i}`));
    expect(fitLimit(list, 500, null)).toBe(500);
    expect(fitLimit(list, 500, "/r/f10")).toBe(500);
    expect(fitLimit(list, 500, "/r/f700")).toBe(1000);
    expect(fitLimit(list, 500, "/r/f1100")).toBe(1500);
    expect(fitLimit([dir("/r/d"), ...list], 1, "/r/d/x")).toBe(1);
  });

  it("marks changed files and folders containing them", async () => {
    gitChanges = [
      { path: "/r/src/lib/a.ts", status: "modified", oldPath: null },
      { path: "/r/README.md", status: "untracked", oldPath: null },
    ];
    setup();
    await vi.waitFor(() => expect(screen.getByTitle("untracked").textContent).toBe("U"));
    expect(screen.getByTitle("Contains changes").textContent).toBe("•");
    expect(row("src").querySelector(".name")!.classList.contains("changed")).toBe(true);
    await fireEvent.click(row("src"));
    await fireEvent.click(await screen.findByText("lib"));
    await vi.waitFor(() => expect(screen.getByTitle("modified").textContent).toBe("M"));
  });

  it("re-runs git status after file changes, coalesced, and on git-changed events", async () => {
    vi.useFakeTimers();
    const { changes } = setup();
    await vi.advanceTimersByTimeAsync(0);
    const gitRuns = () => calls.filter(([c]) => c === "git_status").length;
    expect(gitRuns()).toBe(1);
    changes.apply(["/r/x"]);
    await tick();
    changes.apply(["/r/y"]);
    await tick();
    await vi.advanceTimersByTimeAsync(399);
    expect(gitRuns()).toBe(1);
    await vi.advanceTimersByTimeAsync(1);
    expect(gitRuns()).toBe(2);
    await emit("git-changed");
    await vi.advanceTimersByTimeAsync(400);
    expect(gitRuns()).toBe(3);
  });
});

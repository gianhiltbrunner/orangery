// @vitest-environment happy-dom
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { cleanup, fireEvent, render, screen } from "@testing-library/svelte";
import { tick } from "svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { makeWorkspace } from "../../test/workspace-fixture";
import { Changes } from "../changes.svelte";
import { IpcError } from "../errors";
import { Reveal } from "../reveal.svelte";
import NewFilePrompt from "./NewFilePrompt.svelte";
import Sidebar from "./Sidebar.svelte";
import { treeDeleteTarget, treeMenuAt, treeRow } from "./tree-actions";

beforeEach(() =>
  mockIPC((cmd) => (cmd === "list_dir" || cmd === "git_worktrees" ? [] : null), { shouldMockEvents: true }),
);
afterEach(async () => {
  // Unmount and let the async unlisten run before the IPC mocks go away.
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

describe("tree actions", () => {
  function row(title: string, folder: boolean) {
    const b = document.createElement("button");
    b.className = "row";
    b.title = title;
    if (folder) b.setAttribute("aria-expanded", "false");
    const label = document.createElement("span");
    b.append(label);
    document.body.append(b);
    return label;
  }

  it("reads the row under the pointer", () => {
    expect(treeRow(row("/r/src", true))).toEqual({ path: "/r/src", isDir: true });
    expect(treeRow(document.body)).toBeNull();
    expect(treeRow(null)).toBeNull();
  });

  it("opens the menu on a file (new files go next to it), a folder, or the empty area", () => {
    expect(treeMenuAt(row("/r/src/a.ts", false), 1, 2, "/r")).toEqual({
      x: 1,
      y: 2,
      path: "/r/src/a.ts",
      dir: "/r/src",
      isDir: false,
    });
    expect(treeMenuAt(row("/r/src", true), 1, 2, "/r")).toEqual({
      x: 1,
      y: 2,
      path: "/r/src",
      dir: "/r/src",
      isDir: true,
    });
    expect(treeMenuAt(document.body, 1, 2, "/r")).toEqual({ x: 1, y: 2, path: null, dir: "/r", isDir: true });
  });

  it("deletes the focused row with ⌘⌫ / Delete", () => {
    const target = row("/r/a.ts", false);
    const key = (init: KeyboardEventInit) => {
      const e = new KeyboardEvent("keydown", { bubbles: true, ...init });
      Object.defineProperty(e, "target", { value: target });
      return e;
    };
    expect(treeDeleteTarget(key({ key: "Backspace", metaKey: true }), true)).toEqual({ path: "/r/a.ts", isDir: false });
    expect(treeDeleteTarget(key({ key: "Delete" }), false)).toEqual({ path: "/r/a.ts", isDir: false });
    expect(treeDeleteTarget(key({ key: "Backspace" }), true)).toBeNull();
  });
});

describe("NewFilePrompt", () => {
  it("names the folder, creates on Enter and shows errors until typing", async () => {
    const { ws, deps } = makeWorkspace(
      {},
      { createFile: vi.fn(async () => Promise.reject(new IpcError("exists", "x: exists"))) },
    );
    ws.root = "/r";
    ws.startNewFile("/r/src");
    render(NewFilePrompt, { ws });
    expect(screen.getByText("src")).toBeTruthy();
    const input = screen.getByPlaceholderText<HTMLInputElement>("name.ts, or folder/name.ts");
    await fireEvent.input(input, { target: { value: "x" } });
    await fireEvent.submit(input.form!);
    await vi.waitFor(() => expect(screen.getByText("x already exists")).toBeTruthy());
    expect(deps.createFile).toHaveBeenCalledWith("/r/src/x");
    await fireEvent.input(input, { target: { value: "y" } });
    expect(screen.queryByText("x already exists")).toBeNull();
  });

  it("closes on Escape and on a click outside", async () => {
    const { ws } = makeWorkspace();
    ws.root = "/r";
    ws.startNewFile();
    const { container } = render(NewFilePrompt, { ws });
    expect(screen.getByText("r")).toBeTruthy();
    await fireEvent.keyDown(container.querySelector(".backdrop")!, { key: "Escape" });
    expect(ws.newFile).toBeNull();
    expect(container.querySelector(".backdrop")).toBeNull();
    ws.startNewFile();
    await tick();
    await fireEvent.click(container.querySelector(".backdrop")!);
    expect(ws.newFile).toBeNull();
  });
});

describe("Sidebar", () => {
  function setup(hidden: boolean, root: string | null = null) {
    const { ws, store } = makeWorkspace();
    ws.root = root;
    ws.ready = true;
    const props = {
      ws,
      store,
      changes: new Changes(),
      reveal: new Reveal(),
      hidden,
      width: 200,
      elsewhere: true,
      onpick: vi.fn(),
      ontoggle: vi.fn(),
      oncontextmenu: vi.fn(),
      onkeydown: vi.fn(),
    };
    return { ...render(Sidebar, props), ...props };
  }

  it("offers to open a folder, and hides the tree", async () => {
    const { onpick, ontoggle } = setup(false);
    await fireEvent.click(screen.getByText("Open folder…"));
    expect(onpick).toHaveBeenCalled();
    await fireEvent.click(screen.getByTitle(/^Hide files/));
    expect(ontoggle).toHaveBeenCalled();
  });

  it("shows the rail with a flag when hidden", async () => {
    const { ontoggle, container } = setup(true, "/r");
    await tick();
    expect(container.querySelector(".flag")).toBeTruthy();
    expect(container.querySelector("aside")!.classList.contains("hidden")).toBe(true);
    await fireEvent.click(screen.getByTitle(/^Show files/));
    expect(ontoggle).toHaveBeenCalled();
    expect(screen.getByLabelText("Collapse all")).toBeTruthy();
  });
});

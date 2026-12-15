// @vitest-environment happy-dom
import { cleanup, fireEvent, render, screen } from "@testing-library/svelte";
import { afterEach, describe, expect, it, vi } from "vitest";
import TreeMenu, { type TreeMenuAt } from "./TreeMenu.svelte";

afterEach(() => cleanup());

function setup(at: Partial<TreeMenuAt>, isMac = true) {
  const props = {
    at: { x: 10, y: 20, path: null, dir: "/r", isDir: false, ...at },
    root: "/r",
    isMac,
    onnewfile: vi.fn(),
    onsend: vi.fn(),
    oncopy: vi.fn(),
    ondelete: vi.fn(),
  };
  render(TreeMenu, props);
  return props;
}

const item = (name: RegExp) => screen.getByRole("menuitem", { name });

describe("TreeMenu", () => {
  it("flips above the pointer when it would run past the window's bottom", async () => {
    const rect = vi
      .spyOn(HTMLElement.prototype, "getBoundingClientRect")
      .mockReturnValue({ width: 200, height: 180 } as DOMRect);
    try {
      setup({ x: 40, y: window.innerHeight - 20, path: "/r/a.ts" });
      await Promise.resolve();
      const menu = screen.getByRole("menu");
      expect(menu.style.top).toBe(`${window.innerHeight - 20 - 180}px`);
      expect(menu.style.left).toBe("40px");
    } finally {
      rect.mockRestore();
    }
  });

  it("offers Delete… for a file", async () => {
    const p = setup({ path: "/r/a.ts", dir: "/r" });
    expect(item(/Delete…/).textContent).toContain("⌘⌫");
    await fireEvent.click(item(/Delete…/));
    expect(p.ondelete).toHaveBeenCalledWith("/r/a.ts", false);
  });

  it("offers Delete… for a folder", async () => {
    const p = setup({ path: "/r/src", dir: "/r/src", isDir: true }, false);
    expect(item(/Delete…/).textContent).toContain("Del");
    await fireEvent.click(item(/Delete…/));
    expect(p.ondelete).toHaveBeenCalledWith("/r/src", true);
  });

  it("has only New file… on the empty area", async () => {
    const p = setup({ path: null, isDir: true });
    expect(screen.getAllByRole("menuitem")).toHaveLength(1);
    await fireEvent.click(item(/New file…/));
    expect(p.onnewfile).toHaveBeenCalledWith("/r");
  });

  it("sends and copies paths", async () => {
    const p = setup({ path: "/r/src/a.ts", dir: "/r/src" });
    await fireEvent.click(item(/Send to session/));
    await fireEvent.click(item(/^Copy path/));
    await fireEvent.click(item(/Copy relative path/));
    expect(p.onsend).toHaveBeenCalledWith("/r/src/a.ts");
    expect(p.oncopy.mock.calls).toEqual([["/r/src/a.ts"], ["src/a.ts"]]);
  });
});

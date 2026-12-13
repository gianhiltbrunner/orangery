// @vitest-environment happy-dom
import { afterEach, describe, expect, it, vi } from "vitest";

/** A controllable `prefers-color-scheme: dark` query. */
function fakeMedia(matches: boolean) {
  const listeners: (() => void)[] = [];
  const media = {
    matches,
    addEventListener: (_: string, f: () => void) => listeners.push(f),
    flip(next: boolean) {
      media.matches = next;
      listeners.forEach((f) => f());
    },
  };
  vi.stubGlobal("matchMedia", () => media);
  return media;
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.resetModules();
  delete document.documentElement.dataset.theme;
  delete document.documentElement.dataset.font;
});

describe("appearance", () => {
  it("follows the OS scheme while the theme is system", async () => {
    const media = fakeMedia(false);
    const { appearance } = await import("./theme.svelte");
    expect(appearance.dark).toBe(false);
    media.flip(true);
    expect(appearance.osDark).toBe(true);
    expect(appearance.dark).toBe(true);
  });

  it("lets an explicit theme win and mirrors it on <html>", async () => {
    fakeMedia(true);
    const { appearance } = await import("./theme.svelte");
    const html = document.documentElement;
    appearance.set("light");
    expect(appearance.dark).toBe(false);
    expect(html.dataset.theme).toBe("light");
    appearance.set("dark");
    expect(appearance.dark).toBe(true);
    expect(html.dataset.theme).toBe("dark");
    appearance.set("system");
    expect(appearance.dark).toBe(true);
    expect("theme" in html.dataset).toBe(false);
  });

  it("sets data-font except for the default Geist", async () => {
    fakeMedia(false);
    const { appearance } = await import("./theme.svelte");
    const html = document.documentElement;
    appearance.setFont("mono");
    expect(html.dataset.font).toBe("mono");
    appearance.setFont("system");
    expect(html.dataset.font).toBe("system");
    appearance.setFont("geist");
    expect("font" in html.dataset).toBe(false);
  });
});

// @vitest-environment happy-dom
import { afterEach, describe, expect, it, vi } from "vitest";
import { THEMES } from "./themes";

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
  delete document.documentElement.dataset.scheme;
  document.documentElement.removeAttribute("style");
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

  it("caches the theme for the next start, system as no entry", async () => {
    fakeMedia(false);
    const { appearance, cachedTheme } = await import("./theme.svelte");
    localStorage.removeItem("theme");
    expect(cachedTheme()).toBe("system");
    appearance.set("nord");
    expect(cachedTheme()).toBe("nord");
    appearance.set("system");
    expect(localStorage.getItem("theme")).toBeNull();
    localStorage.setItem("theme", JSON.stringify("no-such-theme"));
    expect(cachedTheme()).toBe("system");
    localStorage.removeItem("theme");
  });

  it("writes the theme's colours and scheme onto <html>", async () => {
    fakeMedia(false);
    const { appearance } = await import("./theme.svelte");
    const html = document.documentElement;
    expect(html.dataset.scheme).toBe("light");
    appearance.set("nord");
    expect(appearance.dark).toBe(true);
    expect(appearance.current.terminal.background).toBe("#2e3440");
    expect(html.style.getPropertyValue("--bg")).toBe("#2e3440");
    expect(html.dataset.scheme).toBe("dark");
    appearance.set("paper");
    expect(appearance.dark).toBe(false);
    expect(html.dataset.scheme).toBe("light");
    appearance.set("gone");
    expect(appearance.theme).toBe("system");
  });

  it("sets the interface scale", async () => {
    fakeMedia(false);
    const { appearance } = await import("./theme.svelte");
    appearance.setScale(120);
    expect(document.documentElement.style.getPropertyValue("--ui-scale")).toBe("1.2");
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

  it("applies the OS scheme's colours as soon as it loads", async () => {
    fakeMedia(true);
    const { appearance } = await import("./theme.svelte");
    const html = document.documentElement;
    expect(appearance.theme).toBe("system");
    expect(appearance.current.id).toBe("dark");
    expect(html.style.getPropertyValue("--bg")).toBe("#1e1e1e");
    expect(html.style.colorScheme).toBe("dark");
    expect(html.dataset.scheme).toBe("dark");
  });

  it("re-applies colours when the OS scheme flips while on System", async () => {
    const media = fakeMedia(false);
    const { appearance } = await import("./theme.svelte");
    const html = document.documentElement;
    expect(html.style.getPropertyValue("--bg")).toBe("#ffffff");
    media.flip(true);
    expect(appearance.current.id).toBe("dark");
    expect(html.style.getPropertyValue("--bg")).toBe("#1e1e1e");
    expect(html.dataset.scheme).toBe("dark");
    media.flip(false);
    expect(html.style.getPropertyValue("--bg")).toBe("#ffffff");
    expect(html.dataset.scheme).toBe("light");
  });

  it("ignores OS scheme flips while an explicit theme is chosen", async () => {
    const media = fakeMedia(false);
    const { appearance } = await import("./theme.svelte");
    const html = document.documentElement;
    appearance.set("paper");
    media.flip(true);
    expect(appearance.current.id).toBe("paper");
    expect(appearance.dark).toBe(false);
    expect(html.style.getPropertyValue("--bg")).toBe("#f3efe6");
    expect(html.dataset.scheme).toBe("light");
  });

  it.each(THEMES.map((t) => [t.id, t] as const))("applies every variable of %s", async (_, t) => {
    fakeMedia(false);
    const { appearance } = await import("./theme.svelte");
    const html = document.documentElement;
    appearance.set(t.id);
    expect(html.dataset.theme).toBe(t.id);
    expect(appearance.current).toEqual(t);
    expect(appearance.dark).toBe(t.dark);
    for (const [name, value] of Object.entries(t.vars)) {
      expect(html.style.getPropertyValue(`--${name}`), name).toBe(value);
    }
    expect(html.style.colorScheme).toBe(t.dark ? "dark" : "light");
  });

  it("leaves no colour of the previous theme behind", async () => {
    fakeMedia(false);
    const { appearance } = await import("./theme.svelte");
    const html = document.documentElement;
    appearance.set("nord");
    appearance.set("light");
    for (const [name, value] of Object.entries(THEMES[0].vars)) {
      expect(html.style.getPropertyValue(`--${name}`), name).toBe(value);
    }
  });

  it("gives the terminal the theme's colours", async () => {
    fakeMedia(false);
    const { appearance } = await import("./theme.svelte");
    appearance.set("solarized-dark");
    expect(appearance.current.terminal).toMatchObject({ background: "#002b36", foreground: "#93a1a1" });
    appearance.set("system");
    expect(appearance.current.terminal.background).toBe("#ffffff");
  });

  it("falls back to System for unknown or removed themes", async () => {
    fakeMedia(true);
    const { appearance } = await import("./theme.svelte");
    const html = document.documentElement;
    appearance.set("nord");
    appearance.set("neon");
    expect(appearance.theme).toBe("system");
    expect("theme" in html.dataset).toBe(false);
    expect(html.style.getPropertyValue("--bg")).toBe("#1e1e1e");
  });

  it.each([
    [80, "0.8"],
    [100, "1"],
    [150, "1.5"],
  ])("sets --ui-scale for %i%%", async (percent, value) => {
    fakeMedia(false);
    const { appearance } = await import("./theme.svelte");
    appearance.setScale(percent);
    expect(document.documentElement.style.getPropertyValue("--ui-scale")).toBe(value);
  });

  it("keeps the scale when the theme changes", async () => {
    fakeMedia(false);
    const { appearance } = await import("./theme.svelte");
    appearance.setScale(130);
    appearance.set("nord");
    appearance.set("system");
    expect(document.documentElement.style.getPropertyValue("--ui-scale")).toBe("1.3");
  });
});

import { describe, expect, it } from "vitest";
import { THEME_IDS, THEMES, themeById, type ThemeVars } from "./themes";

const VAR_NAMES: (keyof ThemeVars)[] = [
  "bg",
  "fg",
  "muted",
  "border",
  "panel",
  "hover",
  "selected",
  "term-bg",
  "link",
  "git-modified",
  "git-added",
  "git-deleted",
  "diff-added-bg",
  "diff-removed-bg",
];

const HEX = /^#[0-9a-f]{6}$/i;
const COLOR = /^(#[0-9a-f]{6}|rgba\(\d+, \d+, \d+, (0|1|0?\.\d+)\))$/i;

/** WCAG relative luminance of a #rrggbb colour. */
function luminance(hex: string) {
  const [r, g, b] = [1, 3, 5].map((i) => {
    const c = parseInt(hex.slice(i, i + 2), 16) / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function contrast(a: string, b: string) {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

describe("themes", () => {
  it("has unique ids and labels, and keeps the original Light and Dark", () => {
    expect(new Set(THEME_IDS).size).toBe(THEMES.length);
    expect(new Set(THEMES.map((t) => t.label)).size).toBe(THEMES.length);
    expect(THEME_IDS).toEqual(THEMES.map((t) => t.id));
    expect(THEME_IDS).toContain("light");
    expect(THEME_IDS).toContain("dark");
    expect(THEME_IDS).not.toContain("system");
  });

  it("offers several light and several dark themes", () => {
    expect(THEMES.filter((t) => !t.dark).length).toBeGreaterThanOrEqual(3);
    expect(THEMES.filter((t) => t.dark).length).toBeGreaterThanOrEqual(3);
  });

  it("keeps the original Light and Dark colours", () => {
    expect(themeById("light")!.vars.bg).toBe("#ffffff");
    expect(themeById("light")!.terminal).toEqual({
      background: "#ffffff",
      foreground: "#1f2328",
      cursor: "#1f2328",
      selectionBackground: "#add6ff",
    });
    expect(themeById("dark")!.vars.bg).toBe("#1e1e1e");
    expect(themeById("dark")!.terminal).toEqual({
      background: "#1e1e1e",
      foreground: "#d4d4d4",
      cursor: "#d4d4d4",
      selectionBackground: "#264f78",
    });
  });

  it("gives softer light themes a background dimmer than Light's", () => {
    const white = luminance(themeById("light")!.vars.bg);
    for (const id of ["paper", "fog", "solarized-light"]) {
      expect(luminance(themeById(id)!.vars.bg), id).toBeLessThan(white);
    }
  });

  describe.each(THEMES.map((t) => [t.id, t] as const))("%s", (_, t) => {
    it("defines every CSS variable as a valid colour", () => {
      expect(Object.keys(t.vars).sort()).toEqual([...VAR_NAMES].sort());
      for (const name of VAR_NAMES) expect(t.vars[name], name).toMatch(COLOR);
    });

    it("derives the terminal colours from the theme", () => {
      expect(t.terminal.background).toBe(t.vars["term-bg"]);
      expect(t.terminal.foreground).toBe(t.vars.fg);
      expect(t.terminal.cursor).toBe(t.vars.fg);
      expect(t.terminal.selectionBackground).toMatch(HEX);
      expect(t.terminal.selectionBackground).not.toBe(t.terminal.background);
    });

    it("uses the terminal background behind the active tab, matching the page", () => {
      // The active tab blends into the terminal below it.
      expect(t.vars["term-bg"]).toBe(t.vars.bg);
    });

    it("has readable text and muted text", () => {
      expect(contrast(t.vars.fg, t.vars.bg)).toBeGreaterThanOrEqual(4.5);
      expect(contrast(t.vars.fg, t.vars.panel)).toBeGreaterThanOrEqual(4.5);
      expect(contrast(t.vars.muted, t.vars.bg)).toBeGreaterThanOrEqual(2.5);
      expect(contrast(t.vars.link, t.vars.bg)).toBeGreaterThanOrEqual(3);
    });

    it("is marked dark exactly when its background is dark", () => {
      expect(luminance(t.vars.bg) < 0.2).toBe(t.dark);
      expect(luminance(t.vars.fg) > luminance(t.vars.bg)).toBe(t.dark);
    });

    it("tells panels and borders apart from the background", () => {
      expect(t.vars.panel).not.toBe(t.vars.bg);
      expect(t.vars.border).not.toBe(t.vars.bg);
    });
  });

  it("finds themes by id and nothing for unknown ids", () => {
    expect(themeById("nord")?.label).toBe("Nord");
    expect(themeById("system")).toBeUndefined();
    expect(themeById("")).toBeUndefined();
    expect(themeById("NORD")).toBeUndefined();
  });
});

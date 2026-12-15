import { readdirSync, readFileSync } from "node:fs";
import { join, relative, sep } from "node:path";
import { describe, expect, it } from "vitest";

// Interface text follows Settings > Appearance > Interface text size through
// the --ui-scale variable. These checks keep new styles from opting out.

const SRC = join(__dirname, "..");

function files(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
    const p = join(dir, e.name);
    if (e.isDirectory()) return e.name === "test" ? [] : files(p);
    return /\.(svelte|css|ts)$/.test(e.name) && !/\.test\.ts$/.test(e.name) ? [p] : [];
  });
}

// Forward slashes on every platform (Windows' relative() uses backslashes).
const sources = files(SRC).map((p) => ({ path: relative(SRC, p).split(sep).join("/"), text: readFileSync(p, "utf8") }));

// The terminal has its own font size setting; pdf.js sizes its text layer to the page.
const EXEMPT = new Set(["lib/Terminal.svelte", "lib/preview/PdfView.svelte"]);

/** `font-size` / `font` declarations (CSS) and `fontSize` (CodeMirror themes) with a px size. */
const PX_FONT = /(font-size:\s*|font:\s*|fontSize:\s*")([^;"\n]*\d(?:\.\d+)?px[^;"\n]*)/g;

describe("interface text scale", () => {
  it("finds the stylesheets to check", () => {
    const paths = sources.map((s) => s.path);
    expect(paths).toContain("app.css");
    expect(paths).toContain("lib/Sessions.svelte");
    expect(paths).toContain("lib/codemirror.ts");
  });

  it("scales every pixel font size outside the terminal and PDF text layer", () => {
    const unscaled: string[] = [];
    for (const { path, text } of sources) {
      if (EXEMPT.has(path)) continue;
      for (const m of text.matchAll(PX_FONT)) {
        if (!m[2].includes("var(--ui-scale)")) unscaled.push(`${path}: ${m[0].trim()}`);
      }
    }
    expect(unscaled).toEqual([]);
  });

  it("sets the base size from --ui-scale, defaulting to 1", () => {
    const css = sources.find((s) => s.path === "app.css")!.text;
    expect(css).toMatch(/--ui-scale:\s*1;/);
    expect(css).toMatch(/font-size:\s*calc\(13px \* var\(--ui-scale\)\)/);
  });

  it.each([
    ["lib/Sessions.svelte", "tab bar", /\.tabs \{[^}]*height: calc\(30px \* var\(--ui-scale\)\)/],
    [
      "lib/Sessions.svelte",
      "new-session menu below the tab bar",
      /\.menu \{[^}]*top: calc\(30px \* var\(--ui-scale\)\)/,
    ],
    ["lib/TreeNode.svelte", "file tree rows", /\.row \{[^}]*height: calc\(22px \* var\(--ui-scale\)\)/],
    ["lib/Preview.svelte", "preview header", /\.bar \{[^}]*height: calc\(32px \* var\(--ui-scale\)\)/],
    ["lib/app/Sidebar.svelte", "sidebar header", /\.bar \{[^}]*height: calc\(32px \* var\(--ui-scale\)\)/],
  ])("grows the %s's fixed height (%s) with the text", (path, _, pattern) => {
    expect(sources.find((s) => s.path === path)!.text).toMatch(pattern);
  });

  it("leaves theme colours to theme.svelte.ts instead of OS media queries", () => {
    const css = sources.find((s) => s.path === "app.css")!.text;
    expect(css).not.toContain("prefers-color-scheme");
    expect(css).toContain(':root[data-scheme="dark"] .shiki');
  });
});

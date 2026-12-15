// Loaded on demand: Shiki core with the JS regex engine (no WASM) and
// grammars fetched per language the first time they are needed.
import { createHighlighterCore, type HighlighterCore } from "shiki/core";
import { createJavaScriptRegexEngine } from "shiki/engine/javascript";
import { bundledLanguages } from "shiki/langs";
import { basename, extname } from "./paths";

const EXT_ALIASES: Record<string, string> = {
  mjs: "js",
  cjs: "js",
  mts: "ts",
  cts: "ts",
  h: "c",
  hpp: "cpp",
  cc: "cpp",
  htm: "html",
  jsonc: "jsonc",
  tf: "hcl",
  zshrc: "sh",
  bashrc: "sh",
};

const FILE_NAMES: Record<string, string> = {
  dockerfile: "docker",
  makefile: "make",
  "cmakelists.txt": "cmake",
  justfile: "just",
  ".gitignore": "ini",
  ".env": "dotenv",
};

export function langFor(path: string): string | null {
  const name = basename(path).toLowerCase();
  const id = FILE_NAMES[name] ?? EXT_ALIASES[extname(path)] ?? extname(path);
  return id && id in bundledLanguages ? id : null;
}

let highlighter: Promise<HighlighterCore> | null = null;

function getHighlighter() {
  highlighter ??= createHighlighterCore({
    themes: [import("@shikijs/themes/github-light"), import("@shikijs/themes/github-dark")],
    langs: [],
    engine: createJavaScriptRegexEngine({ forgiving: true }),
  });
  return highlighter;
}

/** Loads the given languages; unknown ids are ignored. */
export async function prepare(langs: Iterable<string>) {
  const hl = await getHighlighter();
  const loaded = new Set(hl.getLoadedLanguages());
  const missing = [...new Set(langs)].filter(
    (l) => l in bundledLanguages && !loaded.has(l),
  ) as (keyof typeof bundledLanguages)[];
  await Promise.all(missing.map((l) => hl.loadLanguage(bundledLanguages[l])));
  return hl;
}

/**
 * Each distinct token style (a light colour, its dark variant, maybe italic)
 * becomes a short class, instead of the same inline `style` on every token:
 * the HTML for a 40 KB file halves (580 → 290 KB), and with it the time to
 * hand it to the page, parse it and lay it out. `classCss()` has the rules.
 */
const classes = new Map<string, string>();
let css = "";

const styleToClass = {
  name: "orangery:style-to-class",
  span(node: { properties: Record<string, unknown> }) {
    const style = node.properties.style;
    if (typeof style !== "string" || !style) return;
    let name = classes.get(style);
    if (!name) {
      name = `s${classes.size.toString(36)}`;
      classes.set(style, name);
      // Styles come from the bundled themes (colours, font-style), not from files.
      css += `.shiki .${name}{${style}}\n`;
    }
    delete node.properties.style;
    node.properties.class = name;
  },
};

/** The CSS for every token class handed out so far (see `styleToClass`). */
export const classCss = () => css;

/** Highlights with a light/dark dual theme; CSS picks the variant. */
export function toHtml(hl: HighlighterCore, code: string, lang: string) {
  return hl.codeToHtml(code, {
    lang: hl.getLoadedLanguages().includes(lang) ? lang : "text",
    themes: { light: "github-light", dark: "github-dark" },
    defaultColor: "light",
    transformers: [styleToClass],
  });
}

export async function highlight(code: string, lang: string) {
  return toHtml(await prepare([lang]), code, lang);
}

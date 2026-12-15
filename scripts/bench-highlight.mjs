// Shiki and markdown-it timings in Node (V8; the app runs JavaScriptCore, so
// treat these as relative numbers). Usage: node scripts/bench-highlight.mjs
import { createHighlighterCore } from "shiki/core";
import { createJavaScriptRegexEngine } from "shiki/engine/javascript";
import MarkdownIt from "markdown-it";

const unit = `export function computeX(alpha: number, beta: string): string {\n  const value = alpha * 2; // comment\n  return \`\${beta}-\${value}\`;\n}\n\n`;
const code = (kb) => {
  let s = "// file\n";
  while (s.length < kb * 1024) s += unit;
  return s;
};

const t = (label, fn, n = 5) => {
  const times = [];
  let out;
  for (let i = 0; i < n; i++) {
    const s = performance.now();
    out = fn();
    times.push(performance.now() - s);
  }
  times.sort((a, b) => a - b);
  console.log(`${label.padEnd(44)} median ${times[Math.floor(n / 2)].toFixed(1)} ms (first ${times[0].toFixed(1)})`);
  return out;
};

const s0 = performance.now();
const hl = await createHighlighterCore({
  themes: [import("@shikijs/themes/github-light"), import("@shikijs/themes/github-dark")],
  langs: [import("@shikijs/langs/typescript")],
  engine: createJavaScriptRegexEngine({ forgiving: true }),
});
console.log(`highlighter + TS grammar load ${(performance.now() - s0).toFixed(1)} ms`);
const opts = { lang: "typescript", themes: { light: "github-light", dark: "github-dark" }, defaultColor: "light" };
for (const kb of [3, 40, 100, 290]) {
  const src = code(kb);
  const html = t(
    `codeToHtml ${kb} KB (${src.split("\n").length} lines)`,
    () => hl.codeToHtml(src, opts),
    kb > 100 ? 3 : 5,
  );
  console.log(`  html size ${(html.length / 1024).toFixed(0)} KB`);
}

let md = "# notes\n\n";
for (let i = 0; md.length < 30 * 1024; i++) {
  md += `## Section ${i}\n\nParagraph text with \`inline code\` and **bold**.\n\n\`\`\`ts\nconst x${i}: number = ${i};\nconsole.log(x${i});\n\`\`\`\n\n`;
}
const it = new MarkdownIt({ html: false, linkify: true });
t("markdown-it 30 KB, no highlight", () => it.render(md));
const it2 = new MarkdownIt({ html: false, linkify: true, highlight: (c, l) => (l ? hl.codeToHtml(c, opts) : "") });
t("markdown-it 30 KB, Shiki fences", () => it2.render(md));

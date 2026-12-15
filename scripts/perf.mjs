#!/usr/bin/env node
// Measures the real app (release build) with ORANGERY_PERF; see docs/PERFORMANCE.md.
//
//   npm run tauri build -- --no-bundle
//   node scripts/perf.mjs --scenario startup --runs 7
//   node scripts/perf.mjs --scenario full --runs 3
//   node scripts/perf.mjs --scenario idle --runs 2
//
// Options: --bin <path> (default src-tauri/target/release/Orangery),
// --files <n> (generate an n-file source tree in the fixture), --ignored <n>
// (n files in a gitignored node_modules), --fill <lines> (idle: output per
// tab), --idle-ms <ms>, --shell <path> (SHELL for the terminals; defaults to
// yours, so your login shell's startup time counts), --json (raw reports).
//
// Each run gets a fresh settings folder and fixture repo in the temp dir. The
// window opens unfocused and off-screen and the app quits by itself; nothing
// is typed or clicked through the OS.

import { execFileSync, spawn } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const repo = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const args = process.argv.slice(2);
const opt = (name, fallback) => {
  const i = args.indexOf(`--${name}`);
  return i < 0 ? fallback : args[i + 1];
};
const flag = (name) => args.includes(`--${name}`);

const bin = path.resolve(opt("bin", path.join(repo, "src-tauri/target/release/Orangery")));
const scenario = opt("scenario", "startup");
const runs = Number(opt("runs", scenario === "startup" ? 7 : 3));
const files = Number(opt("files", 0));
const ignored = Number(opt("ignored", 0));
const shell = opt("shell", process.env.SHELL || "/bin/zsh");
const idleMs = Number(opt("idle-ms", 20000));
const fill = Number(opt("fill", 20000));

const work = fs.mkdtempSync(path.join(os.tmpdir(), "orangery-perf-"));
const fixture = path.join(work, "project");

function makeFixture() {
  fs.mkdirSync(fixture, { recursive: true });
  const code = (name, kb) => {
    const unit = `export function compute${"X"}(alpha: number, beta: string): string {\n  const value = alpha * 2; // comment\n  return \`\${beta}-\${value}\`;\n}\n\n`;
    let body = `// ${name}\nimport { readFile } from "node:fs/promises";\n\n`;
    while (body.length < kb * 1024) body += unit;
    return body;
  };
  fs.writeFileSync(path.join(fixture, "small.ts"), code("small.ts", 3));
  fs.writeFileSync(path.join(fixture, "medium.ts"), code("medium.ts", 40));
  fs.writeFileSync(path.join(fixture, "big.ts"), code("big.ts", 290));
  let rs = "// lib.rs\nuse std::path::Path;\n\n";
  while (rs.length < 20 * 1024)
    rs += "pub fn list(dir: &Path) -> std::io::Result<Vec<String>> {\n    Ok(vec![dir.display().to_string()])\n}\n\n";
  fs.writeFileSync(path.join(fixture, "lib.rs"), rs);
  let md = "# notes.md\n\nSome *Markdown* with a [link](small.ts).\n\n";
  for (let i = 0; md.length < 30 * 1024; i++) {
    md += `## Section ${i}\n\nParagraph text that goes on for a while, with \`inline code\` and **bold**.\n\n- item one\n- item two\n\n\`\`\`ts\nconst x${i}: number = ${i};\nconsole.log(x${i});\n\`\`\`\n\n`;
  }
  fs.writeFileSync(path.join(fixture, "notes.md"), md);
  const line = "2026-12-13T10:00:00Z INFO request handled path=/api/items status=200 took=12ms\n";
  fs.writeFileSync(
    path.join(fixture, "huge.log"),
    "huge.log\n" + line.repeat(Math.ceil((5 * 1024 * 1024) / line.length)),
  );
  // Build-log style output with colors, ~10 MB.
  const colored = "\x1b[32m   Compiling\x1b[0m some-crate v1.2.3 (/path/to/some/crate) \x1b[2m[build]\x1b[0m\n";
  fs.writeFileSync(path.join(fixture, "stream.log"), colored.repeat(Math.ceil((10 * 1024 * 1024) / colored.length)));
  // A 1x1 PNG.
  fs.writeFileSync(
    path.join(fixture, "image.png"),
    Buffer.from(
      "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==",
      "base64",
    ),
  );
  fs.writeFileSync(path.join(fixture, ".gitignore"), "target/\nnode_modules/\n");
  for (let i = 0; i < files; i++) {
    const dir = path.join(fixture, "src", `m${i % 50}`, `s${Math.floor(i / 50) % 20}`);
    fs.mkdirSync(dir, { recursive: true });
    fs.writeFileSync(path.join(dir, `f${i}.ts`), `export const v${i} = ${i};\n`);
  }
  // Dependencies the repo ignores, like node_modules after `npm install`.
  for (let i = 0; i < ignored; i++) {
    const dir = path.join(fixture, "node_modules", `pkg${i % 2000}`, "lib");
    fs.mkdirSync(dir, { recursive: true });
    fs.writeFileSync(path.join(dir, `m${i}.js`), "module.exports = 1;\n");
  }
  const git = (...a) =>
    execFileSync(
      "git",
      ["-c", "user.name=perf", "-c", "user.email=perf@example.invalid", "-c", "commit.gpgsign=false", ...a],
      {
        cwd: fixture,
        stdio: "ignore",
      },
    );
  git("init", "-q");
  git("add", "-A");
  git("commit", "-q", "-m", "fixture");
}

function writeConfig(dir) {
  fs.rmSync(dir, { recursive: true, force: true });
  fs.mkdirSync(dir, { recursive: true });
  const settings = {
    profiles: [{ id: "shell", name: "Shell", command: "", resume: "", enabled: true }],
    startup: "shell",
    reopenLastFolder: true,
    theme: "dark",
    uiFont: "geist",
    terminalFontSize: 13,
    notifications: false,
    builtins: ["claude", "codex", "opencode", "pi", "shell"],
  };
  fs.writeFileSync(path.join(dir, "settings.json"), JSON.stringify(settings));
  fs.writeFileSync(
    path.join(dir, "sessions.json"),
    JSON.stringify({ version: 1, root: fixture, recents: [], sessions: [], active: {} }),
  );
}

/** pid → { cpuMs, rssKb } for WebKit helper processes and `extra` pids. */
function sample(pids) {
  if (!pids.length) return {};
  let out;
  try {
    out = execFileSync("ps", ["-o", "pid=,time=,rss=,comm=", "-p", pids.join(",")], { encoding: "utf8" });
  } catch (e) {
    out = e.stdout ?? "";
  }
  const res = {};
  for (const line of out.trim().split("\n").filter(Boolean)) {
    const [pid, time, rss, comm] = line.trim().split(/\s+/);
    const parts = time.split(":").map(Number);
    const secs = parts.reduce((acc, p) => acc * 60 + p, 0);
    const kind = comm.match(/WebKit\.(\w+)$/)?.[1] ?? "app";
    res[pid] = { cpuMs: secs * 1000, rssKb: Number(rss), kind };
  }
  return res;
}

function webkitPids() {
  const out = execFileSync("ps", ["-A", "-o", "pid=,comm="], { encoding: "utf8" });
  return out
    .split("\n")
    .filter((l) => /com\.apple\.WebKit\.(WebContent|GPU|Networking)/.test(l))
    .map((l) => l.trim().split(/\s+/)[0]);
}

async function runOnce(i) {
  const dir = path.join(work, `run-${i}`);
  writeConfig(dir);
  const before = new Set(webkitPids());
  const spawnAt = performance.timeOrigin + performance.now();
  const child = spawn(bin, [], {
    env: {
      ...process.env,
      ORANGERY_PERF: dir,
      ORANGERY_PERF_SCENARIO: scenario,
      ORANGERY_PERF_IDLE_MS: String(idleMs),
      ORANGERY_PERF_FILL: String(fill),
      SHELL: shell,
    },
    stdio: "ignore",
  });
  const samples = {};
  const ours = () => [String(child.pid), ...webkitPids().filter((p) => !before.has(p))];
  const poll = setInterval(() => {
    for (const f of fs.readdirSync(dir)) {
      const m = f.match(/^mark-(.+)$/);
      if (m && !samples[m[1]]) {
        const pids = ours();
        samples[m[1]] = { at: JSON.parse(fs.readFileSync(path.join(dir, f), "utf8")).t, pids, usage: sample(pids) };
      }
    }
  }, 20);
  const exited = new Promise((resolve) => child.on("exit", resolve));
  const timeout = setTimeout(() => child.kill("SIGKILL"), scenario === "idle" ? idleMs + 90_000 : 120_000);
  await exited;
  clearTimeout(timeout);
  clearInterval(poll);
  const reportPath = path.join(dir, "report.json");
  if (!fs.existsSync(reportPath)) throw new Error(`run ${i}: no report (app exited without finishing)`);
  return { spawnAt, report: JSON.parse(fs.readFileSync(reportPath, "utf8")), samples };
}

const median = (xs) => {
  const s = xs.filter((x) => Number.isFinite(x)).sort((a, b) => a - b);
  return s.length ? s[Math.floor(s.length / 2)] : NaN;
};
const fmt = (x) => (Number.isFinite(x) ? x.toFixed(1).padStart(8) : "     n/a");

function startupRow({ spawnAt, report }) {
  const m = { ...report.rust, ...report.frontend.marks };
  const rel = (k) => (m[k] ? m[k] - spawnAt : NaN);
  const nav = report.frontend.navigation ?? {};
  return {
    process_start: rel("process_start"),
    main: rel("main"),
    menu_start: rel("menu_start"),
    setup_start: rel("setup_start"),
    window_created: rel("window_created"),
    setup_done: rel("setup_done"),
    html_loaded: nav.responseEnd ? nav.responseEnd - spawnAt : NaN,
    js_start: rel("js_start"),
    mounted: rel("mounted"),
    settings_loaded: rel("settings_loaded"),
    root_opened: rel("root_opened"),
    page_loaded: rel("page_loaded"),
    tree_rendered: rel("tree_rendered"),
    term_start: rel("term_start"),
    pty_spawned: rel("pty_spawned"),
    term_first_output: rel("term_first_output"),
    term_first_render: rel("term_first_render"),
    usable: Math.max(rel("tree_rendered"), rel("term_first_render")),
  };
}

async function main() {
  if (!fs.existsSync(bin)) throw new Error(`no binary at ${bin}; run \`npm run tauri build -- --no-bundle\``);
  makeFixture();
  console.log(
    `orangery perf: ${scenario} x${runs}, shell ${shell}, fixture ${fixture}${files ? ` (+${files} files)` : ""}${ignored ? ` (+${ignored} ignored)` : ""}`,
  );
  const results = [];
  for (let i = 0; i < runs; i++) {
    const r = await runOnce(i);
    if (r.report.frontend.error) console.log(`run ${i}: scenario error: ${r.report.frontend.error}`);
    results.push(r);
    await new Promise((res) => setTimeout(res, 500));
  }
  if (flag("json")) console.log(JSON.stringify(results, null, 2));

  const rows = results.map(startupRow);
  console.log("\nstartup, ms after spawn (median of runs; each run listed)");
  for (const k of Object.keys(rows[0])) {
    console.log(
      `  ${k.padEnd(18)} ${fmt(median(rows.map((r) => r[k])))}   [${rows.map((r) => r[k].toFixed(0)).join(", ")}]`,
    );
  }

  if (scenario === "full") {
    const fr = results.map((r) => r.report.frontend);
    console.log("\npreview (click → content / next frame / highlighted), median ms");
    const names = fr[0].previews?.map((p, i) => `${i}:${p.name}`) ?? [];
    names.forEach((n, i) => {
      const col = (k) => median(fr.map((f) => f.previews?.[i]?.[k]));
      console.log(`  ${n.padEnd(14)} ${fmt(col("contentMs"))} ${fmt(col("paintedMs"))} ${fmt(col("highlightedMs"))}`);
    });
    console.log("\nhighlighting inside the webview (median ms)");
    for (const f of Object.keys(fr[0].micro ?? {})) {
      const col = (k) => median(fr.map((x) => x.micro?.[f]?.[k]));
      console.log(
        `  ${f.padEnd(10)} shiki ${fmt(col("shikiMs"))}  html ${fmt(col("htmlKB"))} KB  DOM+layout ${fmt(col("domAndLayoutMs"))}  next frame ${fmt(col("nextFrameMs"))}  plain text ${fmt(col("plainTextLayoutMs"))}`,
      );
    }
    console.log("\nwatcher → UI, median ms");
    console.log(`  new file in tree   ${fmt(median(fr.map((f) => f.watcher?.treeMedianMs)))}`);
    console.log(`  preview follows    ${fmt(median(fr.map((f) => f.watcher?.previewMedianMs)))}`);
    console.log("\nterminal");
    const t = (sel) => median(fr.map((f) => sel(f.terminal ?? {})));
    console.log(`  echo (data arrives)       ${fmt(t((x) => x.echoMs?.median))} ms median`);
    console.log(`  echo (painted)            ${fmt(t((x) => x.echoPaintMs?.median))} ms median`);
    console.log(
      `  10 MB stream parsed       ${fmt(t((x) => x.stream?.parsedMs))} ms (${fmt(t((x) => x.stream?.mbPerSec))} MB/s)`,
    );
    console.log(`  10 MB stream batches      ${fmt(t((x) => x.stream?.batches))}`);
    console.log(
      `  worst UI stall            ${fmt(t((x) => x.stream?.worstGapMs))} ms (p95 gap ${fmt(t((x) => x.stream?.p95GapMs))} ms, >50 ms: ${fmt(t((x) => x.stream?.gapsOver50ms))})`,
    );
  }

  if (scenario === "idle") {
    console.log("\nidle, per run (6 shell tabs unless noted)");
    for (const r of results) {
      const a = r.samples.idle_start;
      const b = r.samples.idle_end;
      const one = r.samples.one_session;
      if (!a || !b) {
        console.log("  missing samples");
        continue;
      }
      const wall = b.at - a.at;
      const total = (s) => Object.values(s.usage).reduce((acc, u) => acc + u.cpuMs, 0);
      const oneEnd = r.samples.one_session_end;
      if (one && oneEnd) {
        const w = oneEnd.at - one.at;
        console.log(
          `  1 tab: CPU ${(((total(oneEnd) - total(one)) / w) * 100).toFixed(2)}% of one core over ${(w / 1000).toFixed(1)} s`,
        );
      }
      const rss = (s) => Object.values(s.usage).reduce((acc, u) => acc + u.rssKb, 0) / 1024;
      const app = (s) => s.usage[s.pids[0]]?.cpuMs ?? 0;
      console.log(
        `  CPU ${(((total(b) - total(a)) / wall) * 100).toFixed(2)}% of one core over ${(wall / 1000).toFixed(1)} s` +
          ` (app process ${(((app(b) - app(a)) / wall) * 100).toFixed(2)}%, WebKit ${(((total(b) - app(b) - (total(a) - app(a))) / wall) * 100).toFixed(2)}%)`,
      );
      const byKind = (s) =>
        Object.values(s.usage).reduce((acc, u) => ((acc[u.kind] = (acc[u.kind] ?? 0) + u.rssKb / 1024), acc), {});
      if (one) {
        const [k1, k6] = [byKind(one), byKind(a)];
        console.log(
          `  RSS by process, 1 → 6 tabs: ${Object.keys(k6)
            .map((k) => `${k} ${(k1[k] ?? 0).toFixed(0)} → ${k6[k].toFixed(0)} MB`)
            .join(", ")}`,
        );
      }
      if (one)
        console.log(
          `  RSS 1 tab ${rss(one).toFixed(0)} MB → 6 tabs ${rss(a).toFixed(0)} MB (${((rss(a) - rss(one)) / 5).toFixed(1)} MB per extra tab)`,
        );
    }
  }
  fs.rmSync(work, { recursive: true, force: true });
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});

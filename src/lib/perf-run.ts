// The perf scenario (ORANGERY_PERF only; lazy-loaded, never in normal runs).
// It drives the app from inside the page: clicks tree rows, writes files
// through the app's own IPC and types into terminals through the PTY, never
// through OS input. Results go to <perf dir>/report.json, then the app quits.
// Fixtures and the runner: scripts/perf.mjs.

import { invoke } from "@tauri-apps/api/core";
import { ptyWrite, readText, writeText } from "./ipc";
import { mark, marks, now, outputTaps, terminals } from "./perf";

const config = (window as unknown as { __ORANGERY_PERF__: { scenario?: string; idleMs?: number; fill?: number } })
  .__ORANGERY_PERF__;
const scenario = config.scenario ?? "startup";

mark("perf_run_loaded");

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const frame = () => new Promise<number>((r) => requestAnimationFrame(() => r(now())));

/** Resolves with the time `test` first holds, checking on every DOM change (and every 2 ms). */
function until(test: () => boolean, timeout = 20_000): Promise<number> {
  return new Promise((resolve, reject) => {
    if (test()) return resolve(now());
    const done = (fn: () => void) => {
      observer.disconnect();
      clearInterval(timer);
      clearTimeout(limit);
      fn();
    };
    const check = () => test() && done(() => resolve(now()));
    const observer = new MutationObserver(check);
    observer.observe(document.body, { childList: true, subtree: true, characterData: true, attributes: true });
    const timer = setInterval(check, 2);
    const limit = setTimeout(() => done(() => reject(new Error("timeout"))), timeout);
  });
}

const median = (xs: number[]) => {
  const s = [...xs].sort((a, b) => a - b);
  return s.length ? s[Math.floor(s.length / 2)] : NaN;
};
const round = (x: number) => Math.round(x * 100) / 100;

// Startup marks: first tree rows and first terminal output/paint.
let firstSession: number | null = null;
const startup = Promise.all([
  until(() => !!document.querySelector(".tree button.row"), 30_000).then((t) => (marks.tree_rendered ??= t)),
  new Promise<void>((resolve) => {
    const tap = (session: number) => {
      outputTaps.delete(tap);
      firstSession = session;
      mark("term_first_output");
      const entry = terminals.get(session);
      if (!entry) return resolve();
      const sub = entry.term.onRender(() => {
        sub.dispose();
        mark("term_first_render");
        resolve();
      });
    };
    outputTaps.add(tap);
  }),
]);

async function checkpoint(name: string) {
  await invoke("perf_checkpoint", { name });
}

function treeRow(path: string) {
  return document.querySelector<HTMLButtonElement>(`.tree button.row[title="${CSS.escape(path)}"]`);
}

function root() {
  const first = document.querySelector<HTMLButtonElement>(".tree button.row");
  return first ? first.title.slice(0, first.title.lastIndexOf("/")) : "";
}

/** Text of the preview body, if it shows `path`. */
function previewText(path: string) {
  const bar = document.querySelector(".preview .bar .path");
  if (bar?.getAttribute("title") !== path) return null;
  return document.querySelector(".preview .scroll-host")?.textContent ?? null;
}

/** Click → content in the DOM → highlighted (code) → next frame. */
async function previewTiming(path: string, expect: string) {
  const name = path.slice(path.lastIndexOf("/") + 1);
  const row = treeRow(path);
  if (!row) return { name, error: "no tree row" };
  await sleep(200);
  const t0 = now();
  row.click();
  const isImage = /\.(png|jpe?g|gif|svg|webp)$/i.test(name);
  const shown = await until(() =>
    isImage
      ? !!document.querySelector<HTMLImageElement>(".preview .scroll-host img")?.complete && previewText(path) !== null
      : (previewText(path) ?? "").trimStart().startsWith(expect),
  );
  const painted = await frame();
  let highlighted: number | null = null;
  if (/\.(ts|rs|md)$/.test(name)) {
    highlighted = await until(
      () =>
        previewText(path) !== null && !!document.querySelector(".preview .scroll-host .shiki, .preview .markdown h1"),
      5000,
    ).catch(() => null);
  }
  return {
    name,
    contentMs: round(shown - t0),
    paintedMs: round(painted - t0),
    highlightedMs: highlighted === null ? null : round(highlighted - t0),
  };
}

async function previews(dir: string) {
  const out = [];
  // First click loads Shiki and the TS grammar; the second is the warm path.
  for (const [file, expect] of [
    ["small.ts", "// small.ts"],
    ["medium.ts", "// medium.ts"],
    ["big.ts", "// big.ts"],
    ["notes.md", "notes.md"],
    ["huge.log", "huge.log"],
    ["image.png", ""],
    ["lib.rs", "// lib.rs"],
    ["medium.ts", "// medium.ts"],
    ["small.ts", "// small.ts"],
  ]) {
    out.push(await previewTiming(`${dir}/${file}`, expect));
  }
  return out;
}

/** Where highlighting time goes: Shiki (in its worker) vs. inserting the HTML. */
async function micro(dir: string) {
  const hl = await import("./highlighter");
  const out: Record<string, unknown> = {};
  for (const f of ["medium.ts", "big.ts"]) {
    const path = `${dir}/${f}`;
    const text = (await readText(path)).text;
    await hl.highlightFile(path, text);
    const t0 = now();
    const html = (await hl.highlightFile(path, text)) ?? "";
    const t1 = now();
    const div = document.createElement("div");
    div.className = "code";
    div.style.cssText = "position:absolute;left:0;top:0;visibility:hidden";
    document.body.append(div);
    div.innerHTML = html;
    void div.offsetHeight;
    const t2 = now();
    await frame();
    const t3 = now();
    div.remove();
    const pre = document.createElement("pre");
    pre.style.cssText = "position:absolute;left:0;top:0;visibility:hidden";
    document.body.append(pre);
    const t4 = now();
    pre.textContent = text;
    void pre.offsetHeight;
    const t5 = now();
    pre.remove();
    out[f] = {
      shikiMs: round(t1 - t0),
      htmlKB: Math.round(html.length / 1024),
      domAndLayoutMs: round(t2 - t1),
      nextFrameMs: round(t3 - t2),
      plainTextLayoutMs: round(t5 - t4),
    };
  }
  return out;
}

async function watcher(dir: string) {
  const tree: number[] = [];
  for (let i = 0; i < 6; i++) {
    const path = `${dir}/watch-${Date.now()}-${i}.txt`;
    await sleep(400);
    const t0 = now();
    await writeText(path, "x", null);
    tree.push((await until(() => !!treeRow(path), 5000)) - t0);
  }
  // The open preview follows edits.
  const file = `${dir}/small.ts`;
  treeRow(file)?.click();
  await until(() => (previewText(file) ?? "").includes("// small.ts"));
  const preview: number[] = [];
  for (let i = 0; i < 6; i++) {
    await sleep(400);
    const marker = `// small.ts edit ${i}`;
    const t0 = now();
    await writeText(file, `${marker}\nexport const x = ${i};\n`, null);
    preview.push((await until(() => (previewText(file) ?? "").includes(marker), 5000)) - t0);
  }
  return {
    treeMs: tree.map(round),
    treeMedianMs: round(median(tree)),
    previewMs: preview.map(round),
    previewMedianMs: round(median(preview)),
  };
}

/** Waits until a terminal's output contains `needle`, returning the arrival time. */
function waitOutput(session: number, needle: string, timeout = 60_000) {
  const decoder = new TextDecoder();
  let tail = "";
  return new Promise<{ at: number; bytes: number; batches: number }>((resolve, reject) => {
    let bytes = 0;
    let batches = 0;
    const tap = (s: number, chunk: Uint8Array) => {
      if (s !== session) return;
      bytes += chunk.length;
      batches++;
      tail = (tail + decoder.decode(chunk, { stream: true })).slice(-256);
      if (tail.includes(needle)) {
        outputTaps.delete(tap);
        clearTimeout(limit);
        resolve({ at: now(), bytes, batches });
      }
    };
    const limit = setTimeout(
      () => (outputTaps.delete(tap), reject(new Error(`timeout waiting for ${needle}`))),
      timeout,
    );
    outputTaps.add(tap);
  });
}

/** Longest gap between timer callbacks while `work` runs: how long the UI was blocked. */
async function responsiveness<T>(work: Promise<T>) {
  let last = performance.now();
  let worst = 0;
  const gaps: number[] = [];
  let running = true;
  const loop = () => {
    const t = performance.now();
    const gap = t - last;
    gaps.push(gap);
    worst = Math.max(worst, gap);
    last = t;
    if (running) setTimeout(loop, 4);
  };
  setTimeout(loop, 4);
  const result = await work;
  running = false;
  const over50 = gaps.filter((g) => g > 50).length;
  return {
    result,
    worstGapMs: round(worst),
    gapsOver50ms: over50,
    p95GapMs: round(gaps.sort((a, b) => a - b)[Math.floor(gaps.length * 0.95)] ?? 0),
  };
}

async function terminal(dir: string) {
  const session = firstSession;
  const entry = session === null ? undefined : terminals.get(session);
  const id = entry?.ptyId();
  if (session === null || !entry || id == null) return { error: "no terminal" };
  const term = entry.term;
  const parsed = () => new Promise<number>((r) => term.write("", () => r(now())));
  const rendered = () =>
    new Promise<number>((r) => {
      const sub = term.onRender(() => (sub.dispose(), r(now())));
    });

  // Keystroke echo at the shell prompt: PTY round trip, parse, paint.
  await sleep(300);
  const echo: number[] = [];
  const echoPaint: number[] = [];
  for (let i = 0; i < 30; i++) {
    const ch = String.fromCharCode(97 + (i % 26));
    const arrived = waitOutput(session, ch, 5000);
    const painted = rendered();
    const t0 = now();
    await ptyWrite(id, ch);
    const a = await arrived;
    echo.push(a.at - t0);
    echoPaint.push((await painted) - t0);
    await sleep(30);
  }
  await ptyWrite(id, "\x15"); // Ctrl-U clears the typed line.
  await sleep(300);

  // 10 MB of log output.
  const done = "__PERF_DONE__";
  const t0 = now();
  const arrived = waitOutput(session, done, 120_000);
  await ptyWrite(id, `cat '${dir}/stream.log'; printf '__PERF_%s__\\n' DONE\r`);
  const r = await responsiveness(arrived.then(async (a) => ({ ...a, parsed: await parsed() })));
  const painted = await frame();
  const out = r.result;
  return {
    echoMs: { median: round(median(echo)), max: round(Math.max(...echo)) },
    echoPaintMs: { median: round(median(echoPaint)), max: round(Math.max(...echoPaint)) },
    stream: {
      bytes: out.bytes,
      batches: out.batches,
      arrivedMs: round(out.at - t0),
      parsedMs: round(out.parsed - t0),
      paintedMs: round(painted - t0),
      mbPerSec: round(out.bytes / 1024 / 1024 / ((out.parsed - t0) / 1000)),
      worstGapMs: r.worstGapMs,
      p95GapMs: r.p95GapMs,
      gapsOver50ms: r.gapsOver50ms,
    },
  };
}

/** Opens tabs with the app's own new-session shortcut (a DOM event, not OS input). */
async function openSessions(total: number) {
  const isMac = navigator.userAgent.includes("Mac");
  while (terminals.size < total) {
    const before = terminals.size;
    window.dispatchEvent(
      new KeyboardEvent("keydown", {
        code: "KeyT",
        key: "t",
        metaKey: isMac,
        ctrlKey: !isMac,
        shiftKey: !isMac,
        bubbles: true,
      }),
    );
    await until(() => terminals.size > before, 5000);
    await sleep(300);
  }
}

async function main() {
  const result: Record<string, unknown> = { scenario };
  try {
    await startup;
    const nav = performance.getEntriesByType("navigation")[0] as PerformanceNavigationTiming | undefined;
    if (nav) {
      result.navigation = {
        responseEnd: performance.timeOrigin + nav.responseEnd,
        domInteractive: performance.timeOrigin + nav.domInteractive,
        domContentLoaded: performance.timeOrigin + nav.domContentLoadedEventEnd,
        loadEnd: performance.timeOrigin + nav.loadEventEnd,
      };
    }
    result.timeOrigin = performance.timeOrigin;
    result.resources = performance.getEntriesByType("resource").map((e) => ({
      name: e.name.replace(/^.*\//, ""),
      start: round(e.startTime),
      end: round((e as PerformanceResourceTiming).responseEnd),
    }));
    await sleep(500);
    const dir = root();
    if (scenario === "full") {
      result.previews = await previews(dir);
      result.micro = await micro(dir);
      result.watcher = await watcher(dir);
      result.terminal = await terminal(dir);
    } else if (scenario === "idle") {
      await sleep(2000);
      await checkpoint("one_session");
      await sleep((config.idleMs ?? 20_000) / 2);
      await checkpoint("one_session_end");
      await openSessions(6);
      // Some output in every tab, so scrollback is in use like in real sessions.
      const fill = config.fill ?? 20_000;
      for (const [, t] of terminals) {
        const id = t.ptyId();
        if (id !== null && fill > 0) await ptyWrite(id, `seq 1 ${fill}\r`);
      }
      await sleep(3000);
      await checkpoint("idle_start");
      await sleep(config.idleMs ?? 20_000);
      await checkpoint("idle_end");
    }
  } catch (e) {
    result.error = String(e);
  }
  result.marks = marks;
  await invoke("perf_finish", { report: result });
}

main();

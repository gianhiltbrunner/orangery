// Syntax highlighting for the preview, done in a worker so the UI thread only
// inserts the finished HTML. Loaded on demand, like Shiki itself. If the
// worker fails, callers keep showing plain text.
//
// At most one job runs and one waits: a new request replaces the waiting one,
// whose promise rejects with `Superseded` (callers ignore failures anyway). A
// file that keeps changing so highlights only its latest text.
//
// Recently highlighted files are remembered (`cachedFile`), so going back to
// one shows it coloured at once instead of plain text first.
import type { Request, Response } from "./highlight.worker";

type Job = { req: Omit<Request, "id">; resolve: (r: Response) => void; reject: (e: Error) => void };

/** A request replaced by a newer one before it started. */
export class Superseded extends Error {
  constructor() {
    super("highlight request superseded");
  }
}

let worker: Worker | null = null;
let seq = 0;
let running: (Job & { id: number }) | null = null;
let queued: Job | null = null;

function start(): Worker {
  const w = new Worker(new URL("./highlight.worker.ts", import.meta.url), { type: "module" });
  w.onmessage = ({ data }: MessageEvent<Response>) => {
    if (!running || running.id !== data.id) return;
    const job = running;
    running = null;
    if (data.css !== undefined) applyCss(data.css);
    if (data.error) job.reject(new Error(data.error));
    else job.resolve(data);
    pump();
  };
  // A crashed worker fails the job it had; the next one starts a new worker.
  w.onerror = () => {
    w.terminate();
    if (worker === w) worker = null;
    const job = running;
    running = null;
    job?.reject(new Error("highlight worker failed"));
    pump();
  };
  return w;
}

function pump() {
  if (running || !queued) return;
  const job = queued;
  queued = null;
  worker ??= start();
  running = { ...job, id: ++seq };
  worker.postMessage({ ...job.req, id: running.id } as Request);
}

function ask(req: Omit<Request, "id">): Promise<Response> {
  return new Promise((resolve, reject) => {
    queued?.reject(new Superseded());
    queued = { req, resolve, reject };
    pump();
  });
}

/** The token classes' CSS from the worker, in one style element (it only grows). */
let classStyle: HTMLStyleElement | null = null;
function applyCss(css: string) {
  if (typeof document === "undefined") return;
  if (!classStyle) {
    classStyle = document.createElement("style");
    classStyle.dataset.highlight = "";
    document.head.append(classStyle);
  }
  if (classStyle.textContent !== css) classStyle.textContent = css;
}

// ---- Recently highlighted files ----

const CACHE_FILES = 24;
/** Characters of HTML kept at most (UTF-16: about twice that in bytes). */
const CACHE_CHARS = 8_000_000;
const cache = new Map<string, string | null>();
let cacheChars = 0;

/** FNV-1a over the text: with the path and length, tells versions of a file apart. */
function hash(text: string) {
  let h = 0x811c9dc5;
  for (let i = 0; i < text.length; i++) h = Math.imul(h ^ text.charCodeAt(i), 0x01000193);
  return h >>> 0;
}
const cacheKey = (path: string, code: string) => `${path}\0${code.length}\0${hash(code)}`;

function remember(key: string, html: string | null) {
  const old = cache.get(key);
  if (old !== undefined) cacheChars -= old?.length ?? 0;
  cache.delete(key);
  cache.set(key, html);
  cacheChars += html?.length ?? 0;
  for (const [k, v] of cache) {
    if (cache.size <= CACHE_FILES && cacheChars <= CACHE_CHARS) break;
    cache.delete(k);
    cacheChars -= v?.length ?? 0;
  }
}

/** The highlighted HTML for exactly this text of `path`, if it was done recently (null: no language). */
export function cachedFile(path: string, code: string): string | null | undefined {
  const key = cacheKey(path, code);
  const html = cache.get(key);
  if (html !== undefined) {
    // Most recently used last.
    cache.delete(key);
    cache.set(key, html);
  }
  return html;
}

/** Highlighted HTML for a file, or null if its language is unknown. */
export async function highlightFile(path: string, code: string): Promise<string | null> {
  const hit = cachedFile(path, code);
  if (hit !== undefined) return hit;
  const html = (await ask({ path, code })).html ?? null;
  remember(cacheKey(path, code), html);
  return html;
}

/** Highlighted HTML for each code block; "" for blocks without a language. */
export async function highlightBlocks(blocks: { code: string; lang: string }[]): Promise<string[]> {
  return (await ask({ blocks })).htmls ?? [];
}

/** Starts the worker and loads Shiki ahead of the first preview, if idle. */
export function warm() {
  if (worker || running || queued) return;
  ask({ blocks: [] }).catch(() => {});
}

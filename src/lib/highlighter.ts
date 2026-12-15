// Syntax highlighting for the preview, done in a worker so the UI thread only
// inserts the finished HTML. Loaded on demand, like Shiki itself. If the
// worker fails, callers keep showing plain text.
//
// At most one job runs and one waits: a new request replaces the waiting one,
// whose promise rejects with `Superseded` (callers ignore failures anyway). A
// file that keeps changing so highlights only its latest text.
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

/** Highlighted HTML for a file, or null if its language is unknown. */
export async function highlightFile(path: string, code: string): Promise<string | null> {
  return (await ask({ path, code })).html ?? null;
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

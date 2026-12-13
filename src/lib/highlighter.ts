// Syntax highlighting for the preview, done in a worker so the UI thread only
// inserts the finished HTML. Loaded on demand, like Shiki itself. If the
// worker fails, callers keep showing plain text.
import type { Request, Response } from "./highlight.worker";

type Pending = { resolve: (r: Response) => void; reject: (e: Error) => void };

let worker: Worker | null = null;
let seq = 0;
const pending = new Map<number, Pending>();

function ask(req: Omit<Request, "id">): Promise<Response> {
  if (!worker) {
    const w = new Worker(new URL("./highlight.worker.ts", import.meta.url), { type: "module" });
    w.onmessage = ({ data }: MessageEvent<Response>) => {
      const p = pending.get(data.id);
      pending.delete(data.id);
      if (data.error) p?.reject(new Error(data.error));
      else p?.resolve(data);
    };
    // A crashed worker fails what it had; the next request starts a new one.
    w.onerror = () => {
      w.terminate();
      if (worker === w) worker = null;
      for (const p of pending.values()) p.reject(new Error("highlight worker failed"));
      pending.clear();
    };
    worker = w;
  }
  const id = ++seq;
  return new Promise((resolve, reject) => {
    pending.set(id, { resolve, reject });
    worker!.postMessage({ ...req, id } as Request);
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

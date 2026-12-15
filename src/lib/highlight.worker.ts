// Shiki runs here, off the UI thread: highlighting a large file takes
// hundreds of milliseconds in the webview, which used to block the first
// paint of the preview. Requests come from ./highlighter.ts.
import { classCss, langFor, prepare, toHtml } from "./highlight";

export type Request =
  { id: number; path: string; code: string } | { id: number; blocks: { code: string; lang: string }[] };

/** `css`: the rules for every token class so far (the HTML uses classes, not inline styles). */
export type Response = { id: number; html?: string | null; htmls?: string[]; css?: string; error?: string };

/** Answers one request; never throws. */
export async function handle(req: Request): Promise<Response> {
  try {
    if ("blocks" in req) {
      const hl = await prepare(req.blocks.map((b) => b.lang).filter(Boolean));
      const htmls = req.blocks.map((b) => (b.lang ? toHtml(hl, b.code, b.lang) : ""));
      return { id: req.id, htmls, css: classCss() };
    }
    const lang = langFor(req.path);
    return { id: req.id, html: lang ? toHtml(await prepare([lang]), req.code, lang) : null, css: classCss() };
  } catch (e) {
    return { id: req.id, error: String(e) };
  }
}

// Only inside a real worker (tests import `handle` directly).
if ("WorkerGlobalScope" in globalThis) {
  const scope = globalThis as unknown as Worker;
  scope.onmessage = async ({ data }: MessageEvent<Request>) => scope.postMessage(await handle(data));
}

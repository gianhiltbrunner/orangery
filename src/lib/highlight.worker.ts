// Shiki runs here, off the UI thread: highlighting a large file takes
// hundreds of milliseconds in the webview, which used to block the first
// paint of the preview. Requests come from ./highlighter.ts.
import { langFor, prepare, toHtml } from "./highlight";

export type Request =
  | { id: number; path: string; code: string }
  | { id: number; blocks: { code: string; lang: string }[] };

export type Response = { id: number; html?: string | null; htmls?: string[]; error?: string };

const post = (r: Response) => (self as unknown as Worker).postMessage(r);

self.onmessage = async ({ data }: MessageEvent<Request>) => {
  try {
    if ("blocks" in data) {
      const hl = await prepare(data.blocks.map((b) => b.lang).filter(Boolean));
      post({ id: data.id, htmls: data.blocks.map((b) => (b.lang ? toHtml(hl, b.code, b.lang) : "")) });
    } else {
      const lang = langFor(data.path);
      post({ id: data.id, html: lang ? toHtml(await prepare([lang]), data.code, lang) : null });
    }
  } catch (e) {
    post({ id: data.id, error: String(e) });
  }
};

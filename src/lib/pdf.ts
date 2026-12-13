// Loaded on the first PDF only.
import { getDocument, GlobalWorkerOptions, TextLayer } from "pdfjs-dist";
import workerUrl from "pdfjs-dist/build/pdf.worker.min.mjs?url";

GlobalWorkerOptions.workerSrc = workerUrl;

/** Fetches the whole file over the asset protocol and starts parsing it. */
export async function openPdf(url: string) {
  const data = await fetch(url).then((r) => {
    if (!r.ok) throw new Error(`HTTP ${r.status}`);
    return r.arrayBuffer();
  });
  const task = getDocument({ data });
  return { task, doc: await task.promise };
}

export { TextLayer };
export type { PDFDocumentLoadingTask, PDFDocumentProxy } from "pdfjs-dist";

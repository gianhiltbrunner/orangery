import { vi } from "vitest";
import { handle, type Request } from "../lib/highlight.worker";

/**
 * Vitest's DOM has no Web Workers: stands in for the highlight worker and
 * answers in-process with the real handler.
 */
export class InlineWorker {
  onmessage: ((e: MessageEvent) => void) | null = null;
  onerror: ((e: Event) => void) | null = null;

  postMessage(data: Request) {
    handle(data).then((r) => this.onmessage?.({ data: r } as MessageEvent));
  }

  terminate() {}
}

export function installInlineWorker() {
  vi.stubGlobal("Worker", InlineWorker);
}

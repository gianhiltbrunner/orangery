<script lang="ts">
  import { convertFileSrc } from "@tauri-apps/api/core";
  import type { PDFDocumentLoadingTask, PDFDocumentProxy } from "../pdf";

  let { path, version }: { path: string; version: number } = $props();

  let pages: HTMLDivElement;
  let doc = $state<PDFDocumentProxy | null>(null);
  let task: PDFDocumentLoadingTask | null = null;
  let error = $state<string | null>(null);
  let zoom = $state<number | "fit">("fit");
  let base = $state({ width: 612, height: 792 });
  let available = $state(800);

  const scale = $derived(zoom === "fit" ? Math.max(0.25, (available - 32) / base.width) : zoom);

  $effect(() => {
    const url = `${convertFileSrc(path)}?v=${version}`;
    let stale = false;
    import("../pdf")
      .then((m) => m.openPdf(url))
      .then(async (opened) => {
        if (stale) return void opened.task.destroy();
        const first = (await opened.doc.getPage(1)).getViewport({ scale: 1 });
        base = { width: first.width, height: first.height };
        task?.destroy();
        task = opened.task;
        doc = opened.doc;
        error = null;
      })
      .catch((e) => !stale && (error = String(e)));
    return () => (stale = true);
  });

  $effect(() => () => task?.destroy());

  $effect(() => {
    const ro = new ResizeObserver(([e]) => (available = e.contentRect.width));
    ro.observe(pages);
    return () => ro.disconnect();
  });

  // Render pages only as they approach the viewport; re-render on zoom/reload.
  $effect(() => {
    const d = doc;
    const s = scale;
    if (!d) return;
    const rendered = new Set<number>();
    const io = new IntersectionObserver(
      (entries) => {
        for (const e of entries) {
          const n = Number((e.target as HTMLElement).dataset.page);
          if (e.isIntersecting && !rendered.has(n)) {
            rendered.add(n);
            renderPage(d, n, e.target as HTMLDivElement, s);
          }
        }
      },
      { root: pages.closest(".scroll-host"), rootMargin: "100% 0px" },
    );
    pages.querySelectorAll<HTMLDivElement>(".page").forEach((el) => io.observe(el));
    return () => io.disconnect();
  });

  async function renderPage(d: PDFDocumentProxy, n: number, el: HTMLDivElement, s: number) {
    const page = await d.getPage(n);
    const viewport = page.getViewport({ scale: s * devicePixelRatio });
    const canvas = document.createElement("canvas");
    canvas.width = Math.floor(viewport.width);
    canvas.height = Math.floor(viewport.height);
    el.style.width = `${viewport.width / devicePixelRatio}px`;
    el.style.height = `${viewport.height / devicePixelRatio}px`;
    await page.render({ canvas, viewport }).promise;
    el.replaceChildren(canvas);
  }

  const step = (dir: number) => {
    const next = Math.round((scale + dir * 0.25) * 4) / 4;
    zoom = Math.min(5, Math.max(0.25, next));
  };
</script>

<div class="toolbar">
  <button onclick={() => step(-1)} title="Zoom out">−</button>
  <span>{Math.round(scale * 100)}%</span>
  <button onclick={() => step(1)} title="Zoom in">+</button>
  <button class:on={zoom === "fit"} onclick={() => (zoom = "fit")}>Fit width</button>
  {#if doc}<span class="muted">{doc.numPages} {doc.numPages === 1 ? "page" : "pages"}</span>{/if}
</div>

<div class="pages" bind:this={pages}>
  {#if error}
    <p class="muted">Could not open PDF: {error}</p>
  {:else if doc}
    {#each { length: doc.numPages } as _, i (`${version}-${i}`)}
      <div
        class="page"
        data-page={i + 1}
        style:width="{base.width * scale}px"
        style:height="{base.height * scale}px"
      ></div>
    {/each}
  {/if}
</div>

<style>
  .toolbar {
    position: sticky;
    top: 0;
    z-index: 1;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 4px 12px;
    background: var(--bg);
    border-bottom: 1px solid var(--border);
  }
  .toolbar button {
    border: 1px solid var(--border);
    background: var(--panel);
    color: inherit;
    border-radius: 4px;
    padding: 1px 8px;
  }
  .toolbar button.on {
    background: var(--selected);
  }
  .muted {
    color: var(--muted);
  }
  .pages {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 12px;
    padding: 16px;
    background: var(--panel);
    min-height: 100%;
    box-sizing: border-box;
  }
  .page {
    flex: none;
    background: white;
    box-shadow: 0 1px 4px rgba(0, 0, 0, 0.25);
  }
  .page :global(canvas) {
    display: block;
    width: 100%;
    height: 100%;
  }
</style>

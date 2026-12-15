<script lang="ts">
  /** Files larger than this are shown as plain text. */
  const MAX_HIGHLIGHT_BYTES = 100 * 1024;

  let {
    path,
    text,
    lines = null,
  }: { path: string; text: string; lines?: { start: number; end: number } | null } = $props();

  let root: HTMLDivElement;

  // Plain text renders immediately; highlighted HTML replaces it when ready.
  // A file highlighted recently shows coloured at once (see highlighter.ts).
  let html = $state<string | null>(null);
  let shownPath = "";
  let highlighter: typeof import("../highlighter") | null = null;

  $effect(() => {
    const [p, t] = [path, text];
    if (p !== shownPath) {
      html = null;
      shownPath = p;
    }
    if (t.length > MAX_HIGHLIGHT_BYTES) {
      html = null;
      return;
    }
    const cached = highlighter?.cachedFile(p, t);
    if (cached !== undefined) {
      html = cached;
      return;
    }
    let stale = false;
    // Shiki stays out of the startup bundle; it loads with the first code file
    // and runs in a worker, so the plain text paints right away.
    import("../highlighter")
      .then((m) => (highlighter = m).highlightFile(p, t))
      .then(
        (h) => !stale && (html = h),
        () => {},
      );
    return () => (stale = true);
  });

  // Highlight and scroll to lines an agent pointed at; re-applied when the
  // highlighted HTML replaces the plain text.
  $effect(() => {
    const [range, ready] = [lines, html];
    root.querySelectorAll(".line.hl").forEach((el) => el.classList.remove("hl"));
    if (!range) return;
    const rows = root.querySelectorAll(".line");
    if (ready && rows.length) {
      for (let i = range.start - 1; i < Math.min(range.end, rows.length); i++) rows[i]?.classList.add("hl");
      rows[range.start - 1]?.scrollIntoView({ block: "center" });
    } else {
      // Plain text has no per-line elements: scroll by line height.
      const pre = root.querySelector("pre");
      const lh = pre ? parseFloat(getComputedStyle(pre).lineHeight) || 19 : 19;
      root.closest(".scroll-host")?.scrollTo({ top: (range.start - 5) * lh });
    }
  });
</script>

<div bind:this={root} class="code">
  {#if html}
    <!-- eslint-disable-next-line svelte/no-at-html-tags -- Shiki output: the source text is escaped -->
    {@html html}
  {:else}
    <pre class="plain">{text}</pre>
  {/if}
</div>

<style>
  .code :global(.line.hl) {
    background: var(--selected);
  }
  .code :global(pre) {
    margin: 0;
    padding: 12px 16px;
    font: calc(12.5px * var(--ui-scale))/1.5 var(--mono);
    tab-size: 4;
    background: transparent !important;
    min-height: 100%;
    box-sizing: border-box;
    width: max-content;
    min-width: 100%;
  }
</style>

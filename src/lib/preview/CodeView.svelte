<script lang="ts">
  /** Files larger than this are shown as plain text. */
  const MAX_HIGHLIGHT_BYTES = 300 * 1024;

  let { path, text }: { path: string; text: string } = $props();

  // Plain text renders immediately; highlighted HTML replaces it when ready.
  let html = $state<string | null>(null);
  let shownPath = "";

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
    let stale = false;
    // Shiki stays out of the startup bundle; it loads with the first code file.
    import("../highlight")
      .then((m) => {
        const lang = m.langFor(p);
        return lang ? m.highlight(t, lang) : null;
      })
      .then(
        (h) => !stale && (html = h),
        () => {},
      );
    return () => (stale = true);
  });
</script>

{#if html}
  <div class="code">{@html html}</div>
{:else}
  <pre class="code plain">{text}</pre>
{/if}

<style>
  .code :global(pre),
  .plain {
    margin: 0;
    padding: 12px 16px;
    font: 12.5px/1.5 Menlo, "SF Mono", Consolas, "DejaVu Sans Mono", monospace;
    tab-size: 4;
    background: transparent !important;
    min-height: 100%;
    box-sizing: border-box;
    width: max-content;
    min-width: 100%;
  }
</style>

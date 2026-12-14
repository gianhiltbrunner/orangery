<script lang="ts">
  import { fileUrl } from "../ipc";
  import { dirname, resolvePath } from "../paths";

  let {
    path,
    text,
    onopen,
  }: { path: string; text: string; onopen: (path: string) => void } = $props();

  let html = $state("");

  const isExternal = (href: string) => /^[a-z][a-z0-9+.-]*:/i.test(href) || href.startsWith("//");

  /**
   * Renders `src`, calling `show` with plain code blocks first and again once
   * they are highlighted (in a worker, so the text appears without waiting).
   */
  async function render(src: string, file: string, show: (html: string) => void) {
    const [{ default: MarkdownIt }, hl] = await Promise.all([
      import("markdown-it"),
      import("../highlighter"),
    ]);
    const md = new MarkdownIt({ html: false, linkify: true, typographer: false });
    const tokens = md.parse(src, {});
    const blocks = tokens
      .filter((t) => t.type === "fence")
      .map((t) => ({ code: t.content, lang: t.info.trim().split(/\s+/)[0] }));

    const dir = dirname(file);
    const image = md.renderer.rules.image!;
    md.renderer.rules.image = (toks, idx, opts, env, self) => {
      const src = String(toks[idx].attrGet("src") ?? "");
      if (src && !isExternal(src)) {
        toks[idx].attrSet("src", fileUrl(resolvePath(dir, decodeURI(src.split("#")[0]))));
      }
      return image(toks, idx, opts, env, self);
    };
    show(md.renderer.render(tokens, md.options, {}));
    if (!blocks.some((b) => b.lang)) return;
    // markdown-it asks for each fence in document order.
    const highlighted = await hl.highlightBlocks(blocks);
    let i = 0;
    md.options.highlight = () => highlighted[i++] ?? "";
    show(md.renderer.render(tokens, md.options, {}));
  }

  $effect(() => {
    let stale = false;
    // If highlighting fails, the plain rendering stays.
    render(text, path, (h) => !stale && (html = h)).catch(() => {});
    return () => (stale = true);
  });

  // Never let the webview navigate; relative links open in the preview.
  function click(e: MouseEvent) {
    const a = (e.target as HTMLElement).closest("a");
    if (!a) return;
    e.preventDefault();
    const href = a.getAttribute("href") ?? "";
    if (href && !href.startsWith("#") && !isExternal(href)) {
      onopen(resolvePath(dirname(path), decodeURI(href.split("#")[0])));
    }
  }
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
<article class="markdown" onclick={click}>{@html html}</article>

<style>
  .markdown {
    max-width: 860px;
    margin: 0 auto;
    padding: 16px 32px 48px;
    font-size: calc(14px * var(--ui-scale));
    line-height: 1.6;
  }
  .markdown :global(h1),
  .markdown :global(h2) {
    padding-bottom: 0.3em;
    border-bottom: 1px solid var(--border);
  }
  .markdown :global(a) {
    color: var(--link);
  }
  .markdown :global(code) {
    font: 0.9em var(--mono);
    background: var(--panel);
    padding: 0.15em 0.35em;
    border-radius: 4px;
  }
  .markdown :global(pre) {
    padding: 12px 16px;
    border-radius: 6px;
    overflow-x: auto;
    background: var(--panel) !important;
  }
  .markdown :global(pre code) {
    padding: 0;
    background: none;
    font-size: calc(12.5px * var(--ui-scale));
  }
  .markdown :global(img) {
    max-width: 100%;
  }
  .markdown :global(blockquote) {
    margin: 0;
    padding: 0 1em;
    color: var(--muted);
    border-left: 3px solid var(--border);
  }
  .markdown :global(table) {
    border-collapse: collapse;
  }
  .markdown :global(th),
  .markdown :global(td) {
    border: 1px solid var(--border);
    padding: 4px 10px;
  }
  .markdown :global(hr) {
    border: 0;
    border-top: 1px solid var(--border);
  }
</style>

<script lang="ts">
  import { untrack } from "svelte";
  import { fileUrl } from "../ipc";
  import { dirname, resolvePath } from "../paths";

  let {
    path,
    text,
    onopen,
    changes = null,
  }: {
    path: string;
    text: string;
    onopen: (path: string) => void;
    /** The watcher's latest batch: images whose files changed are reloaded. */
    changes?: { tick: number; paths: Set<string> } | null;
  } = $props();

  let article: HTMLElement;

  const isExternal = (href: string) => /^[a-z][a-z0-9+.-]*:/i.test(href) || href.startsWith("//");

  /** Highlighted code blocks of the last render, reused while they don't change. */
  let cache: { key: string; htmls: string[] } | null = null;
  /** Bumped per image file the watcher reported, so only those reload. */
  const imageVersions = new Map<string, number>();
  /** Local image files of the current document. */
  let images = new Set<string>();

  /**
   * Renders `src`, calling `show` with plain code blocks first and again once
   * they are highlighted (in a worker, so the text appears without waiting).
   * If the code blocks are the ones highlighted last time, it renders once.
   */
  async function render(src: string, file: string, show: (html: string) => void) {
    const [{ default: MarkdownIt }, hl] = await Promise.all([import("markdown-it"), import("../highlighter")]);
    const md = new MarkdownIt({ html: false, linkify: true, typographer: false });
    const tokens = md.parse(src, {});
    const blocks = tokens
      .filter((t) => t.type === "fence")
      .map((t) => ({ code: t.content, lang: t.info.trim().split(/\s+/)[0] }));

    const dir = dirname(file);
    const image = md.renderer.rules.image!;
    const found = new Set<string>();
    md.renderer.rules.image = (toks, idx, opts, env, self) => {
      const src = String(toks[idx].attrGet("src") ?? "");
      if (src && !isExternal(src)) {
        const target = resolvePath(dir, decodeURI(src.split("#")[0]));
        found.add(target);
        const v = imageVersions.get(target);
        toks[idx].attrSet("src", fileUrl(target) + (v ? `?v=${v}` : ""));
      }
      return image(toks, idx, opts, env, self);
    };
    const withHighlights = (htmls: string[]) => {
      let i = 0;
      // markdown-it asks for each fence in document order.
      md.options.highlight = () => htmls[i++] ?? "";
      return md.renderer.render(tokens, md.options, {});
    };
    const key = JSON.stringify(blocks);
    if (!blocks.some((b) => b.lang)) {
      show(md.renderer.render(tokens, md.options, {}));
    } else if (cache?.key === key) {
      show(withHighlights(cache.htmls));
    } else {
      show(md.renderer.render(tokens, md.options, {}));
      const htmls = await hl.highlightBlocks(blocks);
      cache = { key, htmls };
      show(withHighlights(htmls));
    }
    images = found;
  }

  /**
   * Replaces the article's content, moving over the <img> elements whose
   * source is unchanged so editing the text doesn't reload its images.
   */
  function show(html: string) {
    const tpl = document.createElement("template");
    tpl.innerHTML = html;
    const old = new Map<string, HTMLImageElement[]>();
    for (const img of article.querySelectorAll("img")) {
      const src = img.getAttribute("src") ?? "";
      old.set(src, [...(old.get(src) ?? []), img]);
    }
    for (const img of tpl.content.querySelectorAll("img")) {
      const keep = old.get(img.getAttribute("src") ?? "")?.shift();
      if (keep && keep.outerHTML === img.outerHTML) img.replaceWith(keep);
    }
    // eslint-disable-next-line svelte/no-dom-manipulating -- the article is ours alone; Svelte renders nothing inside it
    article.replaceChildren(tpl.content);
  }

  $effect(() => {
    const [t, p] = [text, path];
    let stale = false;
    // If highlighting fails, the plain rendering stays.
    render(t, p, (h) => !stale && show(h)).catch(() => {});
    return () => (stale = true);
  });

  // An image file changed on disk: reload just that image (once per batch).
  let seenTick = untrack(() => changes?.tick ?? 0);
  $effect(() => {
    if (!changes || changes.tick === seenTick) return;
    seenTick = changes.tick;
    for (const changed of changes.paths) {
      if (!images.has(changed)) continue;
      const v = (imageVersions.get(changed) ?? 0) + 1;
      imageVersions.set(changed, v);
      const url = fileUrl(changed);
      for (const img of article.querySelectorAll("img")) {
        const src = img.getAttribute("src") ?? "";
        if (src === url || src.startsWith(`${url}?v=`)) img.setAttribute("src", `${url}?v=${v}`);
      }
    }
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
<article class="markdown" bind:this={article} onclick={click}></article>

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

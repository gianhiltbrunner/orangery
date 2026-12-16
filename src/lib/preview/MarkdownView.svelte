<script lang="ts">
  import { untrack } from "svelte";
  import { fileUrl } from "../ipc";
  import { dirname, resolvePath } from "../paths";
  import { editablePlugin, sourceLines } from "./md-edit";

  let {
    path,
    text,
    onopen,
    changes = null,
    ontask,
    onedit,
  }: {
    path: string;
    text: string;
    onopen: (path: string) => void;
    /** The watcher's latest batch: images whose files changed are reloaded. */
    changes?: { tick: number; paths: Set<string> } | null;
    /** A task list checkbox was clicked (its source line); without it, checkboxes are read-only. */
    ontask?: (line: number, checked: boolean) => void;
    /** A block was edited in place: lines `[start, end)` become `text`. Without it, blocks aren't editable. */
    onedit?: (start: number, end: number, text: string) => void;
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
    md.use(editablePlugin);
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
    // Checkboxes are only clickable when ticking can be saved.
    for (const box of article.querySelectorAll<HTMLInputElement>("input.task")) box.disabled = !ontask;
  }

  /**
   * Rendering waits while a block is being edited in place, so a change on
   * disk (an agent writing) can't wipe what is being typed; it renders once
   * the edit ends. Saving an edit then reports the conflict, if any.
   */
  let editingBlock = $state(false);

  $effect(() => {
    const [t, p] = [text, path];
    if (editingBlock) return;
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
    const target = e.target as HTMLElement;
    if (target instanceof HTMLInputElement && target.classList.contains("task")) {
      const line = Number(target.dataset.taskLine);
      if (ontask && Number.isInteger(line)) ontask(line, target.checked);
      else e.preventDefault();
      return;
    }
    const a = target.closest("a");
    if (!a) return;
    e.preventDefault();
    const href = a.getAttribute("href") ?? "";
    if (href && !href.startsWith("#") && !isExternal(href)) {
      onopen(resolvePath(dirname(path), decodeURI(href.split("#")[0])));
    }
  }

  /**
   * Double-click a paragraph, list item or heading to edit its Markdown in
   * place: Enter saves (Shift+Enter for a new line), Escape or clicking away
   * without changes cancels, clicking away with changes saves.
   */
  function dblclick(e: MouseEvent) {
    if (!onedit || editingBlock) return;
    const target = e.target as HTMLElement;
    if (target.closest("a, input, textarea, pre")) return;
    const block = target.closest<HTMLElement>("[data-lines]");
    if (!block || !article.contains(block)) return;
    const [start, end] = (block.dataset.lines ?? "").split("-").map(Number);
    if (!Number.isInteger(start) || !Number.isInteger(end) || end <= start) return;
    e.preventDefault();
    window.getSelection()?.removeAllRanges();
    const original = sourceLines(text, start, end);
    const field = document.createElement("textarea");
    field.className = "block-edit";
    field.value = original;
    field.spellcheck = true;
    field.setAttribute("aria-label", "Edit this block");
    // The field sits in a box with a hint of its keys, styled like the editor.
    const box = document.createElement("div");
    box.className = "block-edit-box";
    const hint = document.createElement("div");
    hint.className = "block-edit-hint";
    hint.textContent = "Enter saves · Shift+Enter new line · Esc cancels";
    // Clicking the hint must not take the focus (that would save).
    hint.addEventListener("mousedown", (m) => m.preventDefault());
    box.append(field, hint);
    const fit = () => {
      field.style.height = "auto";
      field.style.height = `${field.scrollHeight}px`;
    };
    // A list item keeps its <li> (so the list's numbering stays) and gets the
    // field inside; other blocks are swapped for it.
    const inItem = block.tagName === "LI";
    const kids = inItem ? [...block.childNodes] : [];
    let done = false;
    const finish = (save: boolean) => {
      if (done) return;
      done = true;
      const value = field.value;
      if (inItem) block.replaceChildren(...kids);
      else box.replaceWith(block);
      editingBlock = false;
      if (save && value !== original) onedit?.(start, end, value);
    };
    field.addEventListener("input", fit);
    field.addEventListener("keydown", (k) => {
      if (k.key === "Escape") {
        k.preventDefault();
        finish(false);
      } else if (k.key === "Enter" && !k.shiftKey && !k.isComposing) {
        k.preventDefault();
        finish(true);
      }
    });
    field.addEventListener("blur", () => finish(true));
    editingBlock = true;
    if (inItem) block.replaceChildren(box);
    else block.replaceWith(box);
    fit();
    field.focus();
    field.setSelectionRange(field.value.length, field.value.length);
  }
</script>

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
<article
  class="markdown"
  class:editable={!!onedit}
  bind:this={article}
  onclick={click}
  ondblclick={dblclick}
  title={onedit ? "Double-click a paragraph or list item to edit it" : undefined}
></article>

<style>
  /* Task list checkboxes, GitHub style: clickable when ticking can be saved. */
  .markdown :global(li.task-item) {
    list-style: none;
  }
  .markdown :global(li.task-item > input.task) {
    margin: 0 0.4em 0 -1.4em;
    vertical-align: middle;
    cursor: pointer;
  }
  .markdown :global(input.task:disabled) {
    cursor: default;
  }
  /* Blocks that can be edited in place show it on hover. */
  .markdown.editable :global([data-lines]:hover) {
    background: var(--hover);
    border-radius: 3px;
  }
  /* The block being edited looks like the editor (codemirror.ts's theme):
     its font, size and line height, caret and selection, framed like a code block. */
  .markdown :global(.block-edit-box) {
    margin: 0.25em 0;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--panel);
    overflow: hidden;
  }
  .markdown :global(.block-edit-box:focus-within) {
    border-color: var(--link);
  }
  .markdown :global(textarea.block-edit) {
    display: block;
    box-sizing: border-box;
    width: 100%;
    margin: 0;
    padding: 10px 14px;
    resize: none;
    overflow: hidden;
    color: var(--fg);
    caret-color: var(--fg);
    background: transparent;
    border: 0;
    outline: none;
    font-family: Menlo, "SF Mono", Consolas, "DejaVu Sans Mono", monospace;
    font-size: calc(12.5px * var(--ui-scale));
    line-height: 1.5;
    tab-size: 4;
  }
  .markdown :global(textarea.block-edit::selection) {
    background: var(--selected);
  }
  .markdown :global(.block-edit-hint) {
    padding: 3px 14px;
    border-top: 1px solid var(--border);
    color: var(--muted);
    font-size: calc(11px * var(--ui-scale));
    line-height: 1.6;
    user-select: none;
  }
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

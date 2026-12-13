<script lang="ts">
  import { readText, type TextFile } from "./ipc";
  import { kindOf, relativeTo } from "./paths";
  import CodeView from "./preview/CodeView.svelte";
  import ImageView from "./preview/ImageView.svelte";
  import MarkdownView from "./preview/MarkdownView.svelte";
  import PdfView from "./preview/PdfView.svelte";

  let {
    root,
    path,
    version,
    lines = null,
    onopen,
    onclose,
  }: {
    root: string;
    path: string;
    version: number;
    /** Lines to highlight (e.g. from an agent's open_file). */
    lines?: { start: number; end: number } | null;
    onopen: (path: string) => void;
    onclose: () => void;
  } = $props();

  let host: HTMLDivElement;
  let file = $state<TextFile | null>(null);
  let error = $state<string | null>(null);
  let shownPath = "";

  const kind = $derived(kindOf(path));

  // Text kinds: reload on path or version change. On a version bump the old
  // content stays until the new one arrives, so scroll position is kept.
  $effect(() => {
    const [p, k] = [path, kind];
    version;
    if (p !== shownPath) {
      shownPath = p;
      file = null;
      error = null;
      host.scrollTop = 0;
      host.scrollLeft = 0;
    }
    if (k !== "text" && k !== "markdown") return;
    let stale = false;
    readText(p).then(
      (f) => {
        if (stale) return;
        file = f;
        error = null;
      },
      (e) => !stale && (error = String(e)),
    );
    return () => (stale = true);
  });

  const formatSize = (n: number) =>
    n < 1024 ? `${n} B` : n < 1024 ** 2 ? `${(n / 1024).toFixed(1)} KB` : `${(n / 1024 ** 2).toFixed(1)} MB`;
</script>

<div class="preview">
  <header class="bar">
    <span class="path" title={path}>{relativeTo(root, path)}</span>
    {#if file && !error}
      <span class="meta">
        {formatSize(file.size)}{#if file.truncated}&nbsp;· truncated to 2 MB{/if}
      </span>
    {/if}
    <button class="close" onclick={onclose} title="Close preview (Esc)">×</button>
  </header>
  <!-- Focusable so Esc can close the preview after clicking into it. -->
  <div class="scroll-host" bind:this={host} tabindex="-1">
    {#if error}
      <p class="note">{error.includes("No such file") ? "This file no longer exists." : error}</p>
    {:else if kind === "image"}
      <ImageView {path} {version} />
    {:else if kind === "pdf"}
      <PdfView {path} {version} />
    {:else if file?.binary}
      <p class="note">Binary file ({formatSize(file.size)}), not shown.</p>
    {:else if file && kind === "markdown"}
      <MarkdownView {path} text={file.text} {onopen} />
    {:else if file}
      <CodeView {path} text={file.text} {lines} />
    {/if}
  </div>
</div>

<style>
  .preview {
    display: flex;
    flex-direction: column;
    height: 100%;
  }
  .bar {
    display: flex;
    align-items: center;
    gap: 12px;
    height: 32px;
    padding: 0 12px;
    border-bottom: 1px solid var(--border);
    flex: none;
  }
  .path {
    flex: 1;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    direction: rtl;
    text-align: left;
  }
  .meta {
    color: var(--muted);
    white-space: nowrap;
  }
  .close {
    width: 22px;
    height: 22px;
    margin-right: -6px;
    padding: 0;
    border: 0;
    border-radius: 4px;
    background: none;
    color: var(--muted);
    font-size: 16px;
    line-height: 1;
  }
  .close:hover {
    color: var(--fg);
    background: var(--hover);
  }
  .scroll-host:focus {
    outline: none;
  }
  .scroll-host {
    flex: 1;
    overflow: auto;
    min-height: 0;
  }
  .note {
    margin: 16px;
    color: var(--muted);
  }
</style>

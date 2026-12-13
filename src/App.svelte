<script lang="ts">
  import { onMount } from "svelte";
  import { open } from "@tauri-apps/plugin-dialog";
  import FileTree from "./lib/FileTree.svelte";
  import Splitter from "./lib/Splitter.svelte";
  import Terminal from "./lib/Terminal.svelte";
  import { openRoot } from "./lib/ipc";
  import { load, save } from "./lib/storage";

  const MIN_TREE = 140;
  const MIN_PANE = 80;

  let treeWidth = $state(load("treeWidth", 260));
  let termHeight = $state(load("termHeight", 320));
  let root = $state<string | null>(null);
  let selected = $state<string | null>(null);
  let ready = $state(false);
  let error = $state<string | null>(null);
  let main: HTMLElement;

  async function setRoot(path: string) {
    try {
      root = await openRoot(path);
      selected = null;
      error = null;
      save("lastRoot", root);
    } catch (e) {
      error = `Could not open ${path}: ${e}`;
    }
  }

  async function pickFolder() {
    const path = await open({ directory: true, multiple: false, defaultPath: root ?? undefined });
    if (typeof path === "string") await setRoot(path);
  }

  function dragTree(dx: number) {
    treeWidth = Math.max(MIN_TREE, Math.min(window.innerWidth - 200, treeWidth + dx));
  }

  function dragTerm(dy: number) {
    termHeight = Math.max(MIN_PANE, Math.min(main.clientHeight - MIN_PANE, termHeight - dy));
  }

  function onKey(e: KeyboardEvent) {
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "o") {
      e.preventDefault();
      pickFolder();
    }
  }

  onMount(async () => {
    const last = load<string | null>("lastRoot", null);
    if (last) await setRoot(last);
    if (!root) save("lastRoot", null);
    ready = true;
  });

  const folderName = $derived(root?.split(/[\\/]/).filter(Boolean).pop() ?? "");
</script>

<svelte:window onkeydown={onKey} />

<div class="app">
  <aside class="sidebar" style:width="{treeWidth}px">
    <header class="bar">
      <span class="title" title={root ?? ""}>{folderName || "No folder"}</span>
      <button class="link" onclick={pickFolder} title="Open folder (⌘/Ctrl+O)">Open…</button>
    </header>
    <div class="scroll">
      {#if root}
        <FileTree {root} {selected} onselect={(p) => (selected = p)} />
      {:else if ready}
        <div class="empty">
          <button onclick={pickFolder}>Open folder</button>
        </div>
      {/if}
    </div>
  </aside>

  <Splitter axis="x" ondrag={dragTree} ondone={() => save("treeWidth", treeWidth)} />

  <main bind:this={main}>
    <section class="preview">
      {#if error}
        <p class="note">{error}</p>
      {:else if selected}
        <p class="note">{selected}</p>
      {:else}
        <p class="note">Select a file to preview it.</p>
      {/if}
    </section>

    <Splitter axis="y" ondrag={dragTerm} ondone={() => save("termHeight", termHeight)} />

    <section class="term" style:height="{termHeight}px">
      {#if ready}
        {#key root}
          <Terminal />
        {/key}
      {/if}
    </section>
  </main>
</div>

<style>
  .app {
    display: flex;
    height: 100%;
  }
  .sidebar {
    display: flex;
    flex-direction: column;
    flex: none;
    background: var(--panel);
    min-width: 0;
  }
  .bar {
    display: flex;
    align-items: center;
    gap: 8px;
    height: 32px;
    padding: 0 8px 0 12px;
    border-bottom: 1px solid var(--border);
    flex: none;
  }
  .title {
    flex: 1;
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .link {
    border: 0;
    background: none;
    color: var(--muted);
    font: inherit;
    cursor: pointer;
  }
  .link:hover {
    color: var(--fg);
  }
  .scroll {
    flex: 1;
    overflow: auto;
  }
  .empty {
    display: grid;
    place-items: center;
    height: 100%;
  }
  main {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-width: 0;
  }
  .preview {
    flex: 1;
    overflow: auto;
    min-height: 0;
  }
  .term {
    flex: none;
    min-height: 0;
    overflow: hidden;
    background: var(--term-bg);
  }
  .note {
    margin: 16px;
    color: var(--muted);
  }
</style>

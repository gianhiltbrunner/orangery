<script lang="ts">
  import { onMount } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { open } from "@tauri-apps/plugin-dialog";
  import { Changes } from "./lib/changes.svelte";
  import FileTree from "./lib/FileTree.svelte";
  import Preview from "./lib/Preview.svelte";
  import Splitter from "./lib/Splitter.svelte";
  import Sessions from "./lib/Sessions.svelte";
  import SettingsDialog from "./lib/SettingsDialog.svelte";
  import { Settings } from "./lib/settings.svelte";
  import { openRoot } from "./lib/ipc";
  import { basename } from "./lib/paths";
  import { load, save } from "./lib/storage";

  const MIN_TREE = 140;
  const isMac = navigator.userAgent.includes("Mac");
  const MIN_PANE = 80;

  let treeWidth = $state(load("treeWidth", 260));
  let termHeight = $state(load("termHeight", 320));
  let root = $state<string | null>(null);
  let selected = $state<string | null>(null);
  let ready = $state(false);
  let error = $state<string | null>(null);
  let version = $state(0);
  let main: HTMLElement;
  let sessions = $state<Sessions>();
  const changes = new Changes();
  const settings = new Settings();
  let showSettings = $state(false);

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
    if (sessions?.onKey(e)) return;
    const mod = isMac ? e.metaKey : e.ctrlKey && e.shiftKey;
    if (mod && e.code === "KeyO") {
      e.preventDefault();
      pickFolder();
    }
  }

  onMount(() => {
    const unlisten = listen<string[]>("fs-changed", (e) => {
      changes.apply(e.payload);
      if (selected && changes.paths.has(selected)) version++;
    });
    const last = load<string | null>("lastRoot", null);
    Promise.all([settings.load(), last ? setRoot(last) : null]).then(() => {
      if (!root) save("lastRoot", null);
      ready = true;
    });
    return () => unlisten.then((f) => f());
  });

  const folderName = $derived(root ? basename(root) : "");
  const folder = $derived(folderName || "~");
</script>

<svelte:window onkeydown={onKey} />

{#if showSettings}
  <SettingsDialog {settings} onclose={() => (showSettings = false)} />
{/if}

<div class="app">
  <aside class="sidebar" style:width="{treeWidth}px">
    <header class="bar">
      <span class="title" title={root ?? ""}>{folderName || "No folder"}</span>
      <button class="link" onclick={pickFolder} title="Open folder ({isMac ? '⌘O' : 'Ctrl+Shift+O'})">Open…</button>
    </header>
    <div class="scroll">
      {#if root}
        <FileTree {root} {selected} {changes} onselect={(p) => (selected = p)} />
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
      {#if error || settings.error}
        <p class="note">{error ?? settings.error}</p>
      {:else if root && selected}
        <Preview {root} path={selected} {version} onopen={(p) => (selected = p)} />
      {:else}
        <p class="note">Select a file to preview it.</p>
      {/if}
    </section>

    <Splitter axis="y" ondrag={dragTerm} ondone={() => save("termHeight", termHeight)} />

    <section class="term" style:height="{termHeight}px">
      {#if ready}
        <Sessions bind:this={sessions} {folder} {settings} onsettings={() => (showSettings = true)} />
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
    overflow: hidden;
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

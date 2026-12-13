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
  import Workspaces from "./lib/Workspaces.svelte";
  import { Settings } from "./lib/settings.svelte";
  import { loadState, openRoot, saveState } from "./lib/ipc";
  import { notifyUser, setBadge } from "./lib/notify";
  import { basename } from "./lib/paths";
  import { Reveal } from "./lib/reveal.svelte";
  import { parseSaved, sessionLabel, SessionStore } from "./lib/session-store.svelte";
  import { load, save } from "./lib/storage";
  import { appearance } from "./lib/theme.svelte";

  const MIN_TREE = 140;
  const isMac = navigator.userAgent.includes("Mac");
  const MIN_PANE = 80;

  let treeWidth = $state(load("treeWidth", 260));
  let treeHidden = $state(load("treeHidden", false));
  let termHeight = $state(load("termHeight", 320));
  let root = $state<string | null>(null);
  let selected = $state<string | null>(null);
  let ready = $state(false);
  let error = $state<string | null>(null);
  let version = $state(0);
  let main: HTMLElement;
  let sessions = $state<Sessions>();
  const changes = new Changes();
  const reveal = new Reveal();
  const settings = new Settings();
  const store = new SessionStore();
  let showSettings = $state(false);

  store.onattention = (s, message) => {
    if (!settings.notifications) return;
    const where = s.folder ? ` · ${basename(s.folder)}` : "";
    notifyUser(`${sessionLabel(s)}${where}`, message);
  };

  /** Shows `path` in the tree and its sessions in the tab bar. */
  async function setRoot(path: string) {
    try {
      root = await openRoot(path);
      selected = null;
      error = null;
      if (!store.setCurrent(root) && ready) openStartup();
    } catch (e) {
      error = `Could not open ${path}: ${e}`;
    }
  }

  function openStartup() {
    const p = settings.profile(settings.startup);
    if (p) store.add(p, store.current);
  }

  async function pickFolder() {
    const path = await open({ directory: true, multiple: false, defaultPath: root ?? undefined });
    if (typeof path === "string") await setRoot(path);
  }

  function openFile(path: string) {
    selected = path;
    reveal.show(path);
  }

  function dragTree(dx: number) {
    treeWidth = Math.max(MIN_TREE, Math.min(window.innerWidth - 200, treeWidth + dx));
  }

  function dragTerm(dy: number) {
    termHeight = Math.max(MIN_PANE, Math.min(main.clientHeight - MIN_PANE, termHeight - dy));
  }

  function toggleTree() {
    treeHidden = !treeHidden;
    save("treeHidden", treeHidden);
  }

  function onKey(e: KeyboardEvent) {
    if (sessions?.onKey(e)) return;
    const mod = isMac ? e.metaKey : e.ctrlKey && e.shiftKey;
    if (mod && e.code === "KeyO") {
      e.preventDefault();
      pickFolder();
    } else if (mod && e.code === "KeyB") {
      e.preventDefault();
      toggleTree();
    } else if (e.key === "Escape" && selected && (e.target as Element).closest?.(".preview")) {
      // Only from the preview: Esc belongs to the terminal everywhere else.
      selected = null;
    }
  }

  async function restore() {
    await settings.load();
    appearance.set(settings.theme);
    let saved = null;
    try {
      saved = parseSaved(await loadState("sessions"));
    } catch {
      // Start fresh rather than fail on a damaged sessions file.
    }
    if (saved) store.restore(saved);
    // Older builds kept the last folder in localStorage.
    const last = saved?.root ?? load<string | null>("lastRoot", null);
    if (last && settings.reopenLastFolder) await setRoot(last);
    if (!root) store.setCurrent(null);
    if (store.visible.length === 0) openStartup();
    ready = true;
  }

  // Save open tabs (debounced) so they come back after a restart.
  let saveTimer: ReturnType<typeof setTimeout> | undefined;
  $effect(() => {
    if (!ready) return;
    const state = store.serialize();
    clearTimeout(saveTimer);
    saveTimer = setTimeout(() => saveState("sessions", state).catch(() => {}), 300);
  });

  $effect(() => setBadge(store.attentionCount()));

  onMount(() => {
    const unlisten = listen<string[]>("fs-changed", (e) => {
      changes.apply(e.payload);
      if (selected && changes.paths.has(selected)) version++;
    });
    // The native macOS menu's "Settings…" item.
    const unlistenMenu = listen("open-settings", () => (showSettings = true));
    const timer = setInterval(() => store.tick(performance.now()), 500);
    store.setWindowFocused(document.hasFocus());
    restore();
    return () => {
      clearInterval(timer);
      unlisten.then((f) => f());
      unlistenMenu.then((f) => f());
    };
  });

  const treeKey = isMac ? "⌘B" : "Ctrl+Shift+B";
  const elsewhere = $derived(store.list.some((s) => s.folder !== store.current && s.status === "attention"));
</script>

<svelte:window
  onkeydown={onKey}
  onfocus={() => store.setWindowFocused(true)}
  onblur={() => store.setWindowFocused(false)}
/>

{#if showSettings}
  <SettingsDialog {settings} onclose={() => (showSettings = false)} />
{/if}

{#snippet sidebarIcon()}
  <svg width="15" height="15" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.3" aria-hidden="true">
    <rect x="1.5" y="2.5" width="13" height="11" rx="1.5" />
    <line x1="6" y1="2.5" x2="6" y2="13.5" />
  </svg>
{/snippet}

<div class="app">
  {#if treeHidden}
    <nav class="rail">
      <button class="icon" onclick={toggleTree} title="Show files ({treeKey})">
        {@render sidebarIcon()}
        {#if elsewhere}<span class="flag" title="Another folder needs you"></span>{/if}
      </button>
    </nav>
  {/if}
  <!-- Hidden rather than unmounted, so expanded folders survive a toggle. -->
  <aside class="sidebar" class:hidden={treeHidden} style:width="{treeWidth}px">
    <header class="bar">
      <Workspaces {store} {root} onswitch={setRoot} onopen={pickFolder} />
      <button class="icon" onclick={toggleTree} title="Hide files ({treeKey})">{@render sidebarIcon()}</button>
    </header>
    <div class="scroll">
      {#if root}
        {#key root}
          <FileTree {root} {selected} {changes} {reveal} onselect={(p) => (selected = p)} />
        {/key}
      {:else if ready}
        <div class="empty">
          <button onclick={pickFolder}>Open folder</button>
        </div>
      {/if}
    </div>
  </aside>

  {#if !treeHidden}
    <Splitter axis="x" ondrag={dragTree} ondone={() => save("treeWidth", treeWidth)} />
  {/if}

  <main bind:this={main}>
    {#if error || settings.error}
      <p class="note">{error ?? settings.error}</p>
    {/if}
    {#if root && selected}
      <section class="preview">
        <Preview {root} path={selected} {version} onopen={openFile} onclose={() => (selected = null)} />
      </section>

      <Splitter axis="y" ondrag={dragTerm} ondone={() => save("termHeight", termHeight)} />
    {/if}

    <!-- With no file open, the sessions take the whole column. -->
    <section class="term" class:full={!selected} style:height={selected ? `${termHeight}px` : null}>
      {#if ready}
        <Sessions bind:this={sessions} {store} {settings} onsettings={() => (showSettings = true)} />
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
  .sidebar.hidden {
    display: none;
  }
  .icon {
    display: grid;
    place-items: center;
    width: 24px;
    height: 24px;
    padding: 0;
    border: 0;
    border-radius: 4px;
    background: none;
    color: var(--muted);
  }
  .icon:hover {
    color: var(--fg);
    background: var(--hover);
  }
  .rail .icon {
    position: relative;
  }
  .flag {
    position: absolute;
    top: 2px;
    right: 2px;
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: #d29922;
  }
  .rail {
    flex: none;
    width: 32px;
    padding-top: 4px;
    display: flex;
    flex-direction: column;
    align-items: center;
    background: var(--panel);
    border-right: 1px solid var(--border);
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
  .term.full {
    flex: 1;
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

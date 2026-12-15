<script lang="ts">
  import { onMount, untrack } from "svelte";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { open } from "@tauri-apps/plugin-dialog";
  import { agentHandlers, listenAll } from "./lib/app/agent-events";
  import { closeWindow, restore, stateNameFor, StateSaver } from "./lib/app/persistence";
  import { treeDeleteTarget, treeMenuAt } from "./lib/app/tree-actions";
  import { Workspace } from "./lib/app/workspace.svelte";
  import { Changes } from "./lib/changes.svelte";
  import Preview from "./lib/Preview.svelte";
  import Splitter from "./lib/Splitter.svelte";
  import TreeMenu, { type TreeMenuAt } from "./lib/TreeMenu.svelte";
  import Sessions from "./lib/Sessions.svelte";
  import NewFilePrompt from "./lib/app/NewFilePrompt.svelte";
  import Sidebar from "./lib/app/Sidebar.svelte";
  import { Settings } from "./lib/settings.svelte";
  import { setAppIcon, setSelection } from "./lib/ipc";
  import { notifyUser, setBadge } from "./lib/notify";
  import { basename } from "./lib/paths";
  import { Reveal } from "./lib/reveal.svelte";
  import { sessionLabel, SessionStore } from "./lib/session-store.svelte";
  import { isMacPlatform, matchShortcut, shortcutLabel } from "./lib/shortcuts";
  import { load, save } from "./lib/storage";
  import { appearance } from "./lib/theme.svelte";
  import { Throttle } from "./lib/throttle";
  import { handleQuitRequest } from "./lib/quit";

  const MIN_TREE = 140;
  const MIN_PANE = 80;
  const isMac = isMacPlatform();

  let treeWidth = $state(load("treeWidth", 260));
  let treeHidden = $state(load("treeHidden", false));
  let termHeight = $state(load("termHeight", 320));
  let main: HTMLElement;
  let sessions = $state<Sessions>();
  let preview = $state<Preview>();
  const changes = new Changes();
  const reveal = new Reveal();
  const settings = new Settings();
  const store = new SessionStore();
  const ws = new Workspace(store, settings, {
    canLeave: async () => !preview || (await preview.canLeave()),
    hasUnsavedEdits: () => preview?.hasUnsavedEdits() ?? false,
    beginEdit: () => preview?.beginEdit() ?? false,
    activeSession: () => sessions?.activeSession() ?? null,
    send: (text) => sessions?.send(text) ?? null,
    reveal: (path) => reveal.show(path),
  });
  let showSettings = $state(false);
  let settingsSection = $state<"general" | "sessions" | "shortcuts">("general");
  /** The tree's right-click menu: on a row (`path`), or on its empty area (`path` null). */
  let menu = $state<TreeMenuAt | null>(null);
  /** Bumped when the watcher reports the shown file changed. */
  let version = $state(0);
  /**
   * Reloads the shown file when the watcher reports it: at once, then at most
   * every 400 ms while it keeps changing (an agent writing it in bursts).
   */
  const reloadPreview = new Throttle(() => version++, 400);

  // Another file starts fresh: its first change reloads at once.
  $effect(() => {
    void ws.selected;
    reloadPreview.cancel();
  });
  // Leaving the file an agent asked to edit ends that edit.
  $effect(() => {
    void [ws.selected, ws.agentEdit];
    untrack(() => ws.endEditIfLeft());
  });
  $effect(() => ws.dropStalePick());

  // The selection agents read (MCP), 150 ms after it settles.
  let selTimer: ReturnType<typeof setTimeout> | undefined;
  $effect(() => {
    const value = ws.picked ? $state.snapshot(ws.picked) : null;
    clearTimeout(selTimer);
    selTimer = setTimeout(() => setSelection(value).catch(() => {}), 150);
  });

  store.onattention = (s, message) => {
    if (!settings.notifications) return;
    const where = s.folder ? ` · ${basename(s.folder)}` : "";
    notifyUser(`${sessionLabel(s)}${where}`, message);
  };

  function openSettings(section: "general" | "sessions" | "shortcuts" = "general") {
    settingsSection = section;
    showSettings = true;
  }

  async function pickFolder() {
    const path = await open({ directory: true, multiple: false, defaultPath: ws.root ?? undefined });
    if (typeof path === "string") await ws.setRoot(path);
  }

  function onTreeMenu(e: MouseEvent) {
    if (!ws.root) return;
    e.preventDefault();
    menu = treeMenuAt(e.target, e.clientX, e.clientY, ws.root);
  }

  function onTreeKey(e: KeyboardEvent) {
    const row = treeDeleteTarget(e, isMac);
    if (!row) return;
    e.preventDefault();
    deleteFromTree(row.path, row.isDir);
  }

  function deleteFromTree(path: string, isDir: boolean) {
    menu = null;
    ws.deleteFromTree(path, isDir);
  }

  function startNewFile(dir?: string) {
    menu = null;
    ws.startNewFile(dir);
  }

  async function copy(text: string) {
    await navigator.clipboard.writeText(text).catch(() => {});
    menu = null;
    ws.flash("Copied");
  }

  const dragTree = (dx: number) => (treeWidth = Math.max(MIN_TREE, Math.min(window.innerWidth - 200, treeWidth + dx)));
  const dragTerm = (dy: number) =>
    (termHeight = Math.max(MIN_PANE, Math.min(main.clientHeight - MIN_PANE, termHeight - dy)));

  function toggleTree() {
    treeHidden = !treeHidden;
    save("treeHidden", treeHidden);
  }

  /** The app's shortcuts (shortcuts.ts); the session ones go to Sessions. */
  const actions: Partial<Record<string, () => void>> = {
    sendSelection: () => ws.sendCurrent(),
    openFolder: pickFolder,
    toggleTree,
    editFile: () => ws.editShown(),
    newFile: () => startNewFile(),
  };

  function onKey(e: KeyboardEvent) {
    if (sessions?.onKey(e)) return;
    const action = actions[matchShortcut(e, isMac) ?? ""];
    if (!action) return;
    e.preventDefault();
    action();
  }

  function applyAppearance() {
    appearance.set(settings.theme);
    appearance.setFont(settings.uiFont);
    appearance.setScale(settings.uiScale);
  }

  /** Each window saves and restores its own tabs (`sessions`, `sessions-win-2`, …). */
  const label = getCurrentWindow().label;
  const saver = new StateSaver(stateNameFor(label));
  // Save open tabs (debounced) so they come back after a restart.
  $effect(() => {
    if (!ws.ready) return;
    saver.schedule({ ...store.serialize(), file: ws.selected });
  });

  $effect(() => setBadge(store.attentionCount()));

  // The Dock icon follows the theme: light icon for light schemes.
  $effect(() => void setAppIcon(!appearance.dark).catch(() => {}));

  onMount(() => {
    const stop = listenAll({
      ...agentHandlers(ws),
      "fs-changed": (paths: string[]) => {
        changes.apply(paths);
        if (ws.selected && changes.paths.has(ws.selected)) reloadPreview.call();
      },
      // `orangery settings …` / `orangery profile …` (or a hand edit) changed the file.
      "settings-changed": async () => {
        const added = await settings.reload();
        if (!showSettings) applyAppearance();
        if (!added.length) return;
        const names = added.map((p) => `"${p.name}"`).join(", ");
        ws.flash(
          `Profile ${names} added outside Orangery (${added.map((p) => p.command || "shell").join(", ")})`,
          6000,
        );
      },
      // The native macOS menu's "Settings…" and File items.
      "open-settings": () => openSettings(),
      "new-file": () => startNewFile(),
      "quit-requested": () => handleQuitRequest(() => ws.canLeave()).catch(() => {}),
    });
    const timer = setInterval(() => store.tick(performance.now()), 500);
    store.setWindowFocused(document.hasFocus());
    // Closing the window with unsaved edits asks first.
    const unlistenClose = getCurrentWindow().onCloseRequested(async (e) => {
      if (!(await closeWindow(ws, saver))) e.preventDefault();
    });
    restore(ws, { isMain: label === "main", stateName: stateNameFor(label), applyAppearance });
    // Start the highlight worker (and Shiki) while idle, so the first code
    // preview doesn't wait for it; it stays out of the startup bundle.
    const warm = () => import("./lib/highlighter").then((m) => m.warm()).catch(() => {});
    const idle =
      "requestIdleCallback" in window
        ? { id: requestIdleCallback(warm, { timeout: 5000 }), cancel: cancelIdleCallback }
        : { id: setTimeout(warm, 2000), cancel: clearTimeout };
    return () => {
      idle.cancel(idle.id as never);
      reloadPreview.cancel();
      unlistenClose.then((f) => f());
      clearInterval(timer);
      stop();
    };
  });

  const elsewhere = $derived(store.list.some((s) => s.folder !== store.current && s.status === "attention"));
</script>

<svelte:document onselectionchange={() => ws.trackSelection(preview?.scrollHost(), getSelection())} />

<svelte:window
  onkeydown={onKey}
  onclick={() => (menu = null)}
  onfocus={() => store.setWindowFocused(true)}
  onblur={() => store.setWindowFocused(false)}
/>

{#if showSettings}
  <!-- Loaded on first open: it isn't needed to start up. -->
  {#await import("./lib/SettingsDialog.svelte") then { default: SettingsDialog }}
    <SettingsDialog {settings} initial={settingsSection} onclose={() => (showSettings = false)} />
  {/await}
{/if}

<div class="app">
  <Sidebar
    {ws}
    {store}
    {changes}
    {reveal}
    hidden={treeHidden}
    width={treeWidth}
    {elsewhere}
    onpick={pickFolder}
    ontoggle={toggleTree}
    oncontextmenu={onTreeMenu}
    onkeydown={onTreeKey}
  />

  {#if !treeHidden}
    <Splitter axis="x" ondrag={dragTree} ondone={() => save("treeWidth", treeWidth)} />
  {/if}

  <main bind:this={main}>
    {#if ws.error || settings.error}
      <p class="note">{ws.error ?? settings.error}</p>
    {/if}
    {#if ws.root && ws.selected}
      <section class="preview">
        <Preview
          bind:this={preview}
          root={ws.root}
          path={ws.selected}
          editFor={ws.agentEdit}
          oneditdone={(id) => ws.finishEdit(id)}
          vim={settings.editorVim}
          autoEdit={ws.autoEdit}
          {version}
          {changes}
          lines={ws.highlight}
          mode={ws.mode}
          request={ws.request}
          onopen={(p) => ws.openFile(p)}
          onclose={() => ws.closeFile()}
        />
        {#if ws.picked}
          {@const picked = ws.picked}
          <button class="chip" onclick={() => ws.sendCurrent()} title="Type an @-mention into the active session">
            {picked.start ? `Lines ${picked.start}${picked.end !== picked.start ? `–${picked.end}` : ""}` : "Selection"}
            → send to session <kbd>{shortcutLabel("sendSelection", isMac)}</kbd>
          </button>
        {/if}
      </section>

      <Splitter axis="y" ondrag={dragTerm} ondone={() => save("termHeight", termHeight)} />
    {/if}

    <!-- With no file open, the sessions take the whole column. -->
    <section class="term" class:full={!ws.selected} style:height={ws.selected ? `${termHeight}px` : null}>
      {#if ws.ready}
        <Sessions bind:this={sessions} {store} {settings} onsettings={openSettings} />
      {/if}
    </section>
  </main>
</div>

{#if menu}
  <TreeMenu
    at={menu}
    root={ws.root}
    {isMac}
    onnewfile={startNewFile}
    onsend={(path) => (ws.sendToSession(path), (menu = null))}
    oncopy={copy}
    ondelete={deleteFromTree}
  />
{/if}

<NewFilePrompt {ws} />

{#if ws.toast}<div class="toast" role="status">{ws.toast}</div>{/if}

<style>
  .preview {
    position: relative;
  }
  .chip {
    position: absolute;
    right: 14px;
    bottom: 12px;
    padding: 4px 10px;
    border: 1px solid var(--border);
    border-radius: 14px;
    background: var(--bg);
    color: var(--fg);
    box-shadow: 0 2px 10px rgba(0, 0, 0, 0.2);
    cursor: pointer;
  }
  .chip kbd {
    margin-left: 6px;
    color: var(--muted);
    font: inherit;
    font-size: calc(11px * var(--ui-scale));
  }
  .toast {
    position: fixed;
    left: 50%;
    bottom: 18px;
    transform: translateX(-50%);
    z-index: 40;
    padding: 6px 12px;
    border-radius: 6px;
    background: var(--fg);
    color: var(--bg);
    pointer-events: none;
  }
  .app {
    display: flex;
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

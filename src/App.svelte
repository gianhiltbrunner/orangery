<script lang="ts">
  import { onMount, untrack } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { ask, open } from "@tauri-apps/plugin-dialog";
  import { Changes } from "./lib/changes.svelte";
  import FileTree from "./lib/FileTree.svelte";
  import Preview from "./lib/Preview.svelte";
  import Splitter from "./lib/Splitter.svelte";
  import Sessions from "./lib/Sessions.svelte";
  import Workspaces from "./lib/Workspaces.svelte";
  import Worktrees from "./lib/Worktrees.svelte";
  import { sessionProfile, Settings, upgradeSnapshot } from "./lib/settings.svelte";
  import {
    createFile,
    editDone,
    forgetWindow,
    loadState,
    mcpRunning,
    newWindow,
    openRoot,
    sandboxAllow,
    quitApp,
    resolveFolder,
    saveState,
    setAppIcon,
    setSelection,
    type Selection,
    type StateName,
  } from "./lib/ipc";
  import { notifyUser, setBadge } from "./lib/notify";
  import { mark } from "./lib/perf";
  import { basename, dirname, relativeTo } from "./lib/paths";
  import { Reveal } from "./lib/reveal.svelte";
  import { mention, selectedLines } from "./lib/selection";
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
  let preview = $state<Preview>();
  /** "diff" when an agent asked to show a file's changes. */
  let previewMode = $state<"file" | "diff">("file");
  /** Counts agent requests, so a repeat request for the shown file still applies. */
  let previewRequest = $state(0);
  const changes = new Changes();
  const reveal = new Reveal();
  const settings = new Settings();
  const store = new SessionStore();
  let showSettings = $state(false);
  /** A file `orangery edit` (a session's $EDITOR) asked to edit, until the user is done. */
  let agentEdit = $state<{ id: number; path: string; label: string } | null>(null);

  function finishEdit(id: number) {
    editDone(id).catch(() => {});
    if (agentEdit?.id === id) agentEdit = null;
  }

  // Leaving the file (another file, closed preview, other folder) ends the edit,
  // so a waiting program never hangs.
  $effect(() => {
    if (agentEdit && selected !== agentEdit.path) untrack(() => finishEdit(agentEdit!.id));
  });
  let settingsSection = $state<"general" | "sessions" | "shortcuts">("general");

  function openSettings(section: "general" | "sessions" | "shortcuts" = "general") {
    settingsSection = section;
    showSettings = true;
  }
  /** Lines to highlight in the preview (from an agent's open_file). */
  let highlight = $state<{ start: number; end: number } | null>(null);
  /** Last selection made in the preview; kept when focus moves to a terminal. */
  let picked = $state<Selection | null>(null);
  let toast = $state<string | null>(null);
  /** The tree's right-click menu: on a row (`path`), or on its empty area (`path` null). */
  let menu = $state<{ x: number; y: number; path: string | null; dir: string } | null>(null);
  /** The "new file" prompt: the folder it creates in, what's typed, and any error. */
  let newFile = $state<{ dir: string; name: string; error: string | null } | null>(null);
  /** Opens a file straight in the editor once it's shown (new files). */
  let autoEdit = $state<{ path: string; n: number } | null>(null);

  store.onattention = (s, message) => {
    if (!settings.notifications) return;
    const where = s.folder ? ` · ${basename(s.folder)}` : "";
    notifyUser(`${sessionLabel(s)}${where}`, message);
  };

  /**
   * False if the preview has unsaved edits the user wants to keep. Every way
   * of leaving the open file (closing it, switching folders, closing the
   * window, quitting) goes through here; switching between files is handled
   * by the preview itself. A failing dialog never traps the user.
   */
  async function canLeave() {
    try {
      return !preview || (await preview.canLeave());
    } catch {
      return true;
    }
  }

  /** Shows `path` in the tree and its sessions in the tab bar. */
  async function setRoot(path: string) {
    // The open folder picked again (possibly via a symlink): nothing to do.
    const real = await resolveFolder(path).catch(() => path);
    if (real === root) return;
    if (!(await canLeave())) return;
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
    const p = settings.startupProfile();
    if (p) {
      const opts = { requireSandbox: settings.requireSandbox, mcp: settings.mcpServer && settings.mcpRunning };
      store.add(sessionProfile(p, opts), store.current);
    }
  }

  async function pickFolder() {
    const path = await open({ directory: true, multiple: false, defaultPath: root ?? undefined });
    if (typeof path === "string") await setRoot(path);
  }

  /** Opens `path` from the tree: no reveal needed, the row is right there. */
  function selectFile(path: string) {
    selected = path;
    highlight = null;
    previewMode = "file";
  }

  /** Opens a file on request (agent, Markdown link) and reveals it in the tree. */
  function openFile(
    path: string,
    lines: { start: number; end: number } | null = null,
    mode: "file" | "diff" = "file",
  ) {
    selected = path;
    highlight = lines;
    previewMode = mode;
    previewRequest++;
    reveal.show(path);
  }

  function flash(message: string, ms = 2500) {
    toast = message;
    setTimeout(() => toast === message && (toast = null), ms);
  }

  /** Types an @-mention of `path` (and lines) into the active session's prompt. */
  function sendToSession(path: string, start?: number | null, end?: number | null) {
    const s = sessions?.activeSession();
    if (!s) return flash("No running session to send to");
    const label = sessions?.send(`${mention(path, s.folder, start, end)} `);
    if (label) flash(`Sent to ${label}`);
  }

  function sendCurrent() {
    if (picked) sendToSession(picked.path, picked.start, picked.end);
    else if (selected) sendToSession(selected);
  }

  // Track selections in the preview. Selections elsewhere (e.g. clicking into
  // a terminal) keep the last one, so "explain this" still knows what "this" is.
  function onSelectionChange() {
    const host = document.querySelector(".preview .scroll-host");
    const sel = getSelection();
    if (!host || !selected || !sel || !sel.anchorNode || !host.contains(sel.anchorNode)) return;
    if (sel.isCollapsed) {
      picked = null;
      return;
    }
    const code = host.querySelector(".code");
    const lines = code ? selectedLines(code) : null;
    picked = { path: selected, start: lines?.start ?? null, end: lines?.end ?? null, text: sel.toString() };
  }

  let selTimer: ReturnType<typeof setTimeout> | undefined;
  $effect(() => {
    const value = picked ? $state.snapshot(picked) : null;
    clearTimeout(selTimer);
    selTimer = setTimeout(() => setSelection(value).catch(() => {}), 150);
  });

  // Opening a different file drops the old selection.
  $effect(() => {
    if (picked && picked.path !== selected) picked = null;
  });

  function onTreeMenu(e: MouseEvent) {
    if (!root) return;
    const row = (e.target as Element).closest<HTMLElement>("button.row");
    e.preventDefault();
    if (!row?.title) {
      menu = { x: e.clientX, y: e.clientY, path: null, dir: root };
      return;
    }
    // Folders have aria-expanded; a file's new siblings go in its folder.
    const dir = row.hasAttribute("aria-expanded") ? row.title : dirname(row.title);
    menu = { x: e.clientX, y: e.clientY, path: row.title, dir };
  }

  /** Asks for a name for a new file in `dir` (default: the shown file's folder, else the root). */
  function startNewFile(dir?: string) {
    menu = null;
    if (!root) return flash("Open a folder first");
    newFile = { dir: dir ?? (selected && selected.startsWith(root) ? dirname(selected) : root), name: "", error: null };
  }

  async function createNewFile() {
    const prompt = newFile;
    const name = prompt?.name.trim();
    if (!prompt || !name) return;
    const sep = prompt.dir.includes("\\") ? "\\" : "/";
    try {
      const path = await createFile(`${prompt.dir}${sep}${name}`);
      if (newFile === prompt) newFile = null;
      openFile(path);
      autoEdit = { path, n: (autoEdit?.n ?? 0) + 1 };
    } catch (e) {
      prompt.error = String(e).includes("exists") ? `${name} already exists` : String(e);
    }
  }

  async function copy(text: string) {
    await navigator.clipboard.writeText(text).catch(() => {});
    menu = null;
    flash("Copied");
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
    if (mod && e.code === "KeyL") {
      e.preventDefault();
      sendCurrent();
    } else if (mod && e.code === "KeyO") {
      e.preventDefault();
      pickFolder();
    } else if (mod && e.code === "KeyB") {
      e.preventDefault();
      toggleTree();
    } else if (mod && e.code === "KeyE") {
      e.preventDefault();
      if (selected && !preview?.beginEdit()) flash("This file can't be edited here");
    } else if (mod && e.code === "KeyN") {
      e.preventDefault();
      startNewFile();
    }
  }

  function applyAppearance() {
    appearance.set(settings.theme);
    appearance.setFont(settings.uiFont);
    appearance.setScale(settings.uiScale);
  }

  /** Each window saves and restores its own tabs (`sessions`, `sessions-win-2`, …). */
  const isMain = getCurrentWindow().label === "main";
  const stateName = (isMain ? "sessions" : `sessions-${getCurrentWindow().label}`) as StateName;

  async function restore() {
    await settings.load();
    settings.mcpRunning = await mcpRunning().catch(() => false);
    mark("settings_loaded");
    applyAppearance();
    let saved = null;
    try {
      saved = parseSaved(await loadState(stateName));
    } catch {
      // Start fresh rather than fail on a damaged sessions file.
    }
    // A new window (New Window) starts empty.
    if (!isMain && !saved) {
      store.setCurrent(null);
      ready = true;
      return;
    }
    if (saved) {
      // Tabs keep a copy of the profile they were opened with; bring copies
      // of old built-in defaults up to date (e.g. resume's fresh-start fallback).
      saved.sessions = saved.sessions.map((s) => ({ ...s, profile: upgradeSnapshot(s.profile, !s.tabId) }));
      store.restore(saved);
    }
    // Older builds kept the last folder in localStorage.
    const last = saved?.root ?? (isMain ? load<string | null>("lastRoot", null) : null);
    if (last && settings.reopenLastFolder) await setRoot(last);
    // The file that was open, if it's in this folder (the preview checks again).
    const file = saved?.file;
    const base = root?.replace(/[\\/]+$/, "");
    if (base && file && (file.startsWith(`${base}/`) || file.startsWith(`${base}\\`))) openFile(file);
    mark("root_opened");
    if (!root) store.setCurrent(null);
    if (store.visible.length === 0) openStartup();
    ready = true;
  }

  // Save open tabs (debounced) so they come back after a restart.
  let saveTimer: ReturnType<typeof setTimeout> | undefined;
  /** The user is closing this window: its tabs aren't saved any more. */
  let closing = false;
  $effect(() => {
    if (!ready || closing) return;
    const state = { ...store.serialize(), file: selected };
    clearTimeout(saveTimer);
    saveTimer = setTimeout(() => saveState(stateName, state).catch(() => {}), 300);
  });

  $effect(() => setBadge(store.attentionCount()));

  // The Dock icon follows the theme: light icon for light schemes.
  $effect(() => void setAppIcon(!appearance.dark).catch(() => {}));

  onMount(() => {
    const unlisten = listen<string[]>("fs-changed", (e) => {
      changes.apply(e.payload);
      if (selected && changes.paths.has(selected)) version++;
    });
    // `orangery settings …` / `orangery profile …` (or a hand edit) changed the file.
    const unlistenSettings = listen("settings-changed", async () => {
      const added = await settings.reload();
      if (!showSettings) applyAppearance();
      if (added.length) {
        const names = added.map((p) => `"${p.name}"`).join(", ");
        flash(`Profile ${names} added outside Orangery (${added.map((p) => p.command || "shell").join(", ")})`, 6000);
      }
    });
    // The native macOS menu's "Settings…" item.
    const unlistenMenu = listen("open-settings", () => openSettings());
    // The native macOS menu's File items.
    const unlistenNewFile = listen("new-file", () => startNewFile());
    // Agents reporting status (POST /status) and asking to show a file (open_file).
    const unlistenClaudeSession = listen<{ session: number; id: string }>("agent-claude-session", ({ payload: p }) =>
      store.claudeSessionStarted(p.session, p.id),
    );
    const unlistenStatus = listen<{ session: number; state: string; message: string | null }>(
      "agent-status",
      ({ payload: p }) => {
        const now = performance.now();
        if (p.state === "busy") store.progress(p.session, true, now);
        else if (p.state === "idle") store.progress(p.session, false, now);
        else store.notify(p.session, p.message ?? "", now);
      },
    );
    const unlistenOpen = listen<{
      session: number;
      path: string;
      line: number | null;
      endLine: number | null;
      mode: "file" | "diff";
    }>(
      "agent-open-file",
      ({ payload: p }) => {
        const s = store.find(p.session);
        if (!s) return;
        // Don't yank the user to another folder; tell them instead.
        if (s.folder !== root) {
          store.notify(p.session, `Wants to show you ${basename(p.path)}`, performance.now());
          return;
        }
        openFile(p.path, p.line ? { start: p.line, end: p.endLine ?? p.line } : null, p.mode);
      },
    );
    // `orangery edit` (git commit, Claude's Ctrl+G, ...): open it in the editor.
    const unlistenEdit = listen<{ session: number; path: string; id: number }>("agent-edit-file", ({ payload: p }) => {
      if (agentEdit) finishEdit(agentEdit.id);
      if (!root) {
        finishEdit(p.id);
        return flash("Open a folder to edit files in Orangery");
      }
      const s = store.find(p.session);
      agentEdit = { id: p.id, path: p.path, label: s ? sessionLabel(s) : "A session" };
      openFile(p.path);
    });
    // A sandboxed agent asks for a blocked host (MCP request_access): the user decides.
    const unlistenAccess = listen<{ session: number; sandbox: string | null; host: string; reason: string }>(
      "agent-request-access",
      async ({ payload: p }) => {
        if (!p.sandbox) return;
        const s = store.find(p.session);
        const who = s ? sessionLabel(s) : "An agent";
        store.notify(p.session, `Asks to reach ${p.host}`, performance.now());
        const why = p.reason ? `\n\nReason: ${p.reason}` : "";
        const allow = await ask(`${who} asks to reach ${p.host} from its sandbox.${why}\n\nAllow it for this tab's sandbox only?`, {
          title: "Network access",
          kind: "warning",
          okLabel: "Allow",
          cancelLabel: "Deny",
        });
        if (!allow) return flash(`Kept ${p.host} blocked`);
        sandboxAllow(p.sandbox, p.host).then(
          () => flash(`Allowed ${p.host} for ${who}`),
          (e) => flash(`Couldn't allow ${p.host}: ${e}`, 6000),
        );
      },
    );
    const timer = setInterval(() => store.tick(performance.now()), 500);
    store.setWindowFocused(document.hasFocus());
    // Closing the window or quitting (Cmd+Q, our own menu item) with unsaved
    // edits asks first.
    const unlistenClose = getCurrentWindow().onCloseRequested(async (e) => {
      if (!(await canLeave())) return e.preventDefault();
      // Closed by the user (quitting doesn't come here): its tabs go with it.
      closing = true;
      clearTimeout(saveTimer);
      await forgetWindow().catch(() => {});
    });
    const unlistenQuit = listen("quit-requested", async () => {
      if (await canLeave()) quitApp();
    });
    restore();
    return () => {
      unlistenClose.then((f) => f());
      unlistenQuit.then((f) => f());
      clearInterval(timer);
      for (const u of [
        unlisten,
        unlistenMenu,
        unlistenStatus,
        unlistenClaudeSession,
        unlistenOpen,
        unlistenSettings,
        unlistenEdit,
        unlistenNewFile,
        unlistenAccess,
      ]) {
        u.then((f) => f());
      }
    };
  });

  const treeKey = isMac ? "⌘B" : "Ctrl+Shift+B";
  const elsewhere = $derived(store.list.some((s) => s.folder !== store.current && s.status === "attention"));
</script>

<svelte:document onselectionchange={onSelectionChange} />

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
  <aside class="sidebar" class:hidden={treeHidden} style:width="{treeWidth}px" oncontextmenu={onTreeMenu}>
    <header class="bar">
      <Workspaces {store} {root} onswitch={setRoot} onopen={pickFolder} onnewwindow={() => newWindow().catch(() => {})} />
      <button class="icon" onclick={toggleTree} title="Hide files ({treeKey})">{@render sidebarIcon()}</button>
    </header>
    <Worktrees {store} {root} onswitch={setRoot} />
    <div class="scroll">
      {#if root}
        {#key root}
          <FileTree {root} {selected} {changes} {reveal} onselect={selectFile} />
        {/key}
      {:else if ready}
        <div class="empty">
          <button class="open" onclick={pickFolder}>
            <span>Open folder…</span><kbd>{isMac ? "⌘O" : "Ctrl+Shift+O"}</kbd>
          </button>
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
        <Preview
          bind:this={preview}
          {root}
          path={selected}
          editFor={agentEdit}
          oneditdone={finishEdit}
          vim={settings.editorVim}
          {autoEdit}
          {version}
          lines={highlight}
          mode={previewMode}
          request={previewRequest}
          onopen={(p) => openFile(p)}
          onclose={() => (selected = null)}
        />
        {#if picked}
          <button class="chip" onclick={sendCurrent} title="Type an @-mention into the active session">
            {picked.start ? `Lines ${picked.start}${picked.end !== picked.start ? `–${picked.end}` : ""}` : "Selection"}
            → send to session <kbd>{isMac ? "⌘L" : "Ctrl+Shift+L"}</kbd>
          </button>
        {/if}
      </section>

      <Splitter axis="y" ondrag={dragTerm} ondone={() => save("termHeight", termHeight)} />
    {/if}

    <!-- With no file open, the sessions take the whole column. -->
    <section class="term" class:full={!selected} style:height={selected ? `${termHeight}px` : null}>
      {#if ready}
        <Sessions bind:this={sessions} {store} {settings} onsettings={openSettings} />
      {/if}
    </section>
  </main>
</div>

{#if menu}
  <div class="ctx" role="menu" style:left="{menu.x}px" style:top="{menu.y}px">
    <button role="menuitem" onclick={() => startNewFile(menu!.dir)}>
      New file… <kbd>{isMac ? "⌘N" : "Ctrl+Shift+N"}</kbd>
    </button>
    {#if menu.path}
      {@const path = menu.path}
      <hr />
      <button role="menuitem" onclick={() => (sendToSession(path), (menu = null))}>
        Send to session <kbd>{isMac ? "⌘L" : ""}</kbd>
      </button>
      <button role="menuitem" onclick={() => copy(path)}>Copy path</button>
      {#if root}
        <button role="menuitem" onclick={() => copy(path.slice(root!.length + 1))}>Copy relative path</button>
      {/if}
    {/if}
  </div>
{/if}

{#if newFile}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div
    class="backdrop"
    onclick={(e) => e.target === e.currentTarget && (newFile = null)}
    onkeydown={(e) => e.key === "Escape" && (newFile = null)}
  >
    <form class="newfile" onsubmit={(e) => (e.preventDefault(), createNewFile())}>
      <label for="newfile-name">
        New file in <strong>{root && newFile.dir !== root ? relativeTo(root, newFile.dir) : basename(newFile.dir)}</strong>
      </label>
      <!-- svelte-ignore a11y_autofocus -->
      <input
        id="newfile-name"
        bind:value={newFile.name}
        oninput={() => newFile && (newFile.error = null)}
        placeholder="name.ts, or folder/name.ts"
        autofocus
        spellcheck="false"
        autocapitalize="off"
        autocomplete="off"
      />
      {#if newFile.error}<p class="error">{newFile.error}</p>{/if}
      <p class="hint">Enter creates it and opens it for editing · Esc cancels</p>
    </form>
  </div>
{/if}

{#if toast}<div class="toast" role="status">{toast}</div>{/if}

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
  .chip kbd,
  .ctx kbd {
    margin-left: 6px;
    color: var(--muted);
    font: inherit;
    font-size: calc(11px * var(--ui-scale));
  }
  .ctx hr {
    border: 0;
    border-top: 1px solid var(--border);
    margin: 4px 0;
  }
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 40;
    display: flex;
    justify-content: center;
    align-items: flex-start;
    padding-top: 15vh;
    background: rgba(0, 0, 0, 0.15);
  }
  .newfile {
    width: min(420px, calc(100vw - 32px));
    padding: 12px;
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: 8px;
    box-shadow: 0 12px 32px rgba(0, 0, 0, 0.3);
  }
  .newfile label {
    display: block;
    margin-bottom: 8px;
    color: var(--muted);
  }
  .newfile label strong {
    color: var(--fg);
    font-weight: 500;
  }
  .newfile input {
    box-sizing: border-box;
    width: 100%;
    padding: 6px 8px;
    color: var(--fg);
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 5px;
    font-family: var(--mono);
    outline: none;
  }
  .newfile input:focus {
    border-color: var(--link);
  }
  .newfile .error {
    margin: 8px 0 0;
    color: var(--git-deleted);
  }
  .newfile .hint {
    margin: 8px 0 0;
    color: var(--muted);
    font-size: calc(11px * var(--ui-scale));
  }
  .ctx {
    position: fixed;
    z-index: 30;
    min-width: 190px;
    padding: 4px;
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: 6px;
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.3);
  }
  .ctx button {
    display: flex;
    justify-content: space-between;
    width: 100%;
    padding: 5px 8px;
    border: 0;
    border-radius: 4px;
    background: none;
    color: inherit;
    text-align: left;
  }
  .ctx button:hover {
    background: var(--selected);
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
    height: calc(32px * var(--ui-scale));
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
  /* Like a row of the session menu (Sessions.svelte), on its own card. */
  .empty .open {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 9px 12px;
    color: var(--fg);
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: 6px;
    box-shadow: 0 4px 16px rgba(0, 0, 0, 0.12);
  }
  .empty .open:hover {
    background: var(--selected);
  }
  .empty .open kbd {
    color: var(--muted);
    font: inherit;
    font-size: calc(11px * var(--ui-scale));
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

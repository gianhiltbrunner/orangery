<script lang="ts">
  import { ask } from "@tauri-apps/plugin-dialog";
  import { untrack } from "svelte";
  import { EditSession } from "./edit-session.svelte";
  import { errorKind } from "./errors";
  import { git } from "./git-status.svelte";
  import { readText, writeText, type TextFile } from "./ipc";
  import { basename, kindOf, relativeTo } from "./paths";
  import CodeView from "./preview/CodeView.svelte";
  import DiffView from "./preview/DiffView.svelte";
  import EditView from "./preview/EditView.svelte";
  import ImageView from "./preview/ImageView.svelte";
  import MarkdownView from "./preview/MarkdownView.svelte";
  import { replaceLines, toggleTask } from "./preview/md-edit";
  import PdfView from "./preview/PdfView.svelte";

  let {
    root,
    path,
    version,
    lines = null,
    mode = "file",
    request = 0,
    onopen,
    onclose,
    editFor = null,
    oneditdone,
    vim = false,
    autoEdit = null,
    changes = null,
  }: {
    root: string;
    path: string;
    version: number;
    /** Lines to highlight (e.g. from an agent's open_file). */
    lines?: { start: number; end: number } | null;
    /** "diff" opens the file's uncommitted changes instead of its content. */
    mode?: "file" | "diff";
    /** Bumped per agent request, so asking again re-applies `mode`. */
    request?: number;
    onopen: (path: string) => void;
    onclose: () => void;
    /** A file `orangery edit` opened (e.g. as git's $EDITOR): edit it right away. */
    editFor?: { id: number; path: string; label: string } | null;
    /** The edit `editFor` started has ended (Done, Esc, or dropped). */
    oneditdone?: (id: number) => void;
    /** Vim keys: `i` edits, j/k/gg/G/Ctrl-d/u move; in the editor `:w` / `:q`. */
    vim?: boolean;
    /** Open this file in the editor once it's loaded (e.g. a file just created); `n` per request. */
    autoEdit?: { path: string; n: number } | null;
    /** The watcher's latest batch (Markdown reloads the images that changed). */
    changes?: { tick: number; paths: Set<string> } | null;
  } = $props();

  const isMac = navigator.userAgent.includes("Mac");

  let host: HTMLDivElement;
  let file = $state<TextFile | null>(null);
  let error = $state<string | null>(null);
  /** The error is that the file is gone (deleted or moved away). */
  let missing = $state(false);
  let shownPath = "";
  /** Shown view: follows `mode` on every new file or request; the toggle overrides it. */
  let view = $derived.by(() => {
    path;
    request;
    return mode;
  });
  let edit = $state<EditSession | null>(null);
  let saveError = $state<string | null>(null);
  /** Why the last change made in the rendered Markdown (a tick, an edited block) wasn't saved. */
  let patchNote = $state<string | null>(null);

  const kind = $derived(kindOf(path));
  const changed = $derived(git.status(path));
  const editing = $derived(edit?.path === path ? edit : null);
  const editable = $derived(
    (kind === "text" || kind === "markdown") && !!file && !file.binary && !file.truncated && view === "file",
  );

  /**
   * Saves a change made in the rendered Markdown: `change` gets the text as
   * shown and returns the new one (null: the lines it meant aren't there).
   * Saved only if the file on disk is still that version, like an edit: an
   * agent's newer version is never overwritten. Then the view follows disk.
   */
  async function patch(change: (text: string) => string | null) {
    const f = file;
    const p = path;
    if (!f || f.truncated || editing) return;
    patchNote = null;
    const next = change(f.text);
    const reload = () =>
      readText(p).then(
        (fresh) => p === path && (file = fresh),
        () => {},
      );
    if (next === null) {
      patchNote = "That part of the file changed: nothing was saved.";
      return void reload();
    }
    if (next === f.text) return;
    try {
      const r = await writeText(p, next, f.token);
      if (r.status === "saved") {
        if (p === path && file === f) file = { ...f, text: next, token: r.token, size: new Blob([next]).size };
      } else {
        patchNote = "This file changed on disk, so your change wasn't saved. Here's the new version.";
        void reload();
      }
    } catch (e) {
      patchNote = `Could not save: ${e}`;
      void reload();
    }
  }
  const ontask = (line: number, checked: boolean) => patch((t) => toggleTask(t, line, checked));
  const onedit = (start: number, end: number, text: string) => patch((t) => replaceLines(t, start, end, text));

  // Text kinds: reload on path or version change. On a version bump the old
  // content stays until the new one arrives, so scroll position is kept.
  $effect(() => {
    const [p, k] = [path, kind];
    version;
    if (p !== shownPath) {
      shownPath = p;
      file = null;
      patchNote = null;
      error = null;
      host.scrollTop = 0;
      host.scrollLeft = 0;
    }
    if (k !== "text" && k !== "markdown") return;
    let stale = false;
    readText(p).then(
      (f) => {
        if (stale) return;
        // Unchanged content (e.g. only touched): keep it, nothing re-renders.
        const same = file && !error && f.token === file.token && f.text === file.text;
        if (!same) file = f;
        error = null;
        if (edit?.path === p) edit.diskChanged(f);
      },
      (e) => {
        if (stale) return;
        error = String(e);
        missing = errorKind(e) === "not_found";
        if (edit?.path === p && missing) edit.diskChanged("deleted");
      },
    );
    return () => (stale = true);
  });

  // `orangery edit`: open the requested file in the editor once it's loaded.
  let agentEdit = $state<{ id: number; path: string } | null>(null);
  /** The last request started: each one opens the editor once. */
  let startedId = 0;
  $effect(() => {
    const r = editFor;
    if (!r || r.path !== path || !file || r.id === startedId) return;
    if (edit && edit.path !== path) return; // the switch prompt below decides first
    untrack(() => {
      startedId = r.id;
      agentEdit = { id: r.id, path: r.path };
      if (file!.binary || file!.truncated) return (void (agentEdit = null), oneditdone?.(r.id));
      view = "file";
      edit = new EditSession(path, file!);
      saveError = null;
    });
  });
  // ... and report when that edit ends, however it ends.
  $effect(() => {
    const [e, a] = [edit, agentEdit];
    if (a && (!e || e.path !== a.path)) {
      agentEdit = null;
      untrack(() => oneditdone?.(a.id));
    }
  });
  const waiting = $derived(editFor && agentEdit?.id === editFor.id && editing ? editFor : null);

  // A new file (or another request) opens straight in the editor.
  let autoEdited = 0;
  $effect(() => {
    const r = autoEdit;
    if (!r || r.n === autoEdited || r.path !== path || !file) return;
    autoEdited = r.n;
    untrack(() => editable && !edit && startEdit());
  });

  /** ⌘E: edit the shown file; false if it can't be edited. */
  export function beginEdit() {
    if (editing) return true;
    if (!editable) return false;
    startEdit();
    return true;
  }

  let editor = $state<EditView>();
  let history = $state({ undo: 0, redo: 0 });

  // Switching files with unsaved edits: ask, and go back to them if wanted.
  $effect(() => {
    const p = path;
    const e = edit;
    if (!e || e.path === p) return;
    if (!e.dirty) {
      edit = null;
      return;
    }
    confirmDiscard(e).then((discard) => {
      if (edit !== e) return;
      if (discard) edit = null;
      else onopen(e.path);
    });
  });

  function confirmDiscard(e: EditSession) {
    return ask(`Discard your unsaved changes to ${basename(e.path)}?`, {
      title: "Unsaved changes",
      kind: "warning",
      okLabel: "Discard",
      cancelLabel: "Keep editing",
    });
  }

  /** For the parent: the element selections are tracked in. */
  export function scrollHost(): HTMLElement | undefined {
    return host;
  }

  /** For the parent: the shown file has edits that aren't saved. */
  export function hasUnsavedEdits() {
    return !!edit?.dirty;
  }

  /** For the parent: true if nothing is unsaved or the user agreed to drop it. */
  export async function canLeave() {
    return !edit?.dirty || (await confirmDiscard(edit));
  }

  function startEdit() {
    if (!file || !editable) return;
    edit = new EditSession(path, file);
    history = { undo: 0, redo: 0 };
    saveError = null;
  }

  async function stopEdit() {
    if (waiting && edit?.dirty) {
      // Done for a waiting program: keep the text, it's what it reads next.
      await save();
      if (edit?.dirty) return;
    } else if (edit?.dirty && !(await confirmDiscard(edit))) return;
    edit = null;
    host.focus();
  }

  async function close() {
    if (await canLeave()) onclose();
  }

  async function save(overwrite = false) {
    const e = editing;
    if (!e || e.saving) return;
    try {
      saveError = null;
      if (!(await e.save(writeText, overwrite))) {
        // Changed on disk since we loaded it: show what's there now.
        await readText(e.path).then(
          (f) => (e.conflict = f),
          () => (e.conflict = "deleted"),
        );
      }
    } catch (err) {
      saveError = String(err);
    }
  }

  /** What vim's `:w` / `:q` do in the editor: `:q` closes the file, like quitting vim. */
  const vimActions = {
    save: () => save(),
    quit: async (force: boolean) => {
      if (force) edit = null;
      else await stopEdit(); // asks about unsaved edits; "keep editing" stays
      if (!edit) onclose();
    },
  };

  /** Vim keys in the read-only preview; true if handled. */
  let lastKey = "";
  function vimKey(e: KeyboardEvent) {
    const key = e.ctrlKey ? `C-${e.key}` : e.key;
    const prev = lastKey;
    lastKey = key;
    if (e.metaKey || e.altKey || (e.ctrlKey && !["d", "u"].includes(e.key))) return false;
    const page = host.clientHeight;
    switch (key) {
      case "i":
      case "e":
        if (!editable) return false;
        startEdit();
        return true;
      case "j":
        host.scrollBy({ top: 40 });
        return true;
      case "k":
        host.scrollBy({ top: -40 });
        return true;
      case "G":
        host.scrollTop = host.scrollHeight;
        return true;
      case "g":
        if (prev !== "g") return true;
        lastKey = "";
        host.scrollTop = 0;
        return true;
      case "C-d":
        host.scrollBy({ top: page / 2 });
        return true;
      case "C-u":
        host.scrollBy({ top: -page / 2 });
        return true;
    }
    return false;
  }

  // Esc closes the preview (asking about unsaved edits); while editing, Esc
  // and Cmd/Ctrl+S belong to the editor (with vim, Esc is vim's: leave with :q).
  function onKey(e: KeyboardEvent) {
    if (!editing && vim && e.key !== "Escape" && vimKey(e)) {
      e.preventDefault();
      e.stopPropagation();
      return;
    }
    if (!editing) {
      if (e.key === "Escape") {
        e.stopPropagation();
        close();
      }
      return;
    }
    if (e.key === "Escape") {
      e.stopPropagation();
      // CodeMirror handled it (e.g. closed its search panel); vim uses Esc itself.
      if (!e.defaultPrevented && !vim) stopEdit();
    } else if ((isMac ? e.metaKey : e.ctrlKey) && e.key.toLowerCase() === "s") {
      e.preventDefault();
      e.stopPropagation();
      save();
    }
  }

  const formatSize = (n: number) =>
    n < 1024 ? `${n} B` : n < 1024 ** 2 ? `${(n / 1024).toFixed(1)} KB` : `${(n / 1024 ** 2).toFixed(1)} MB`;
  const saveKey = isMac ? "⌘S" : "Ctrl+S";
  const editKey = isMac ? "⌘E" : "Ctrl+Shift+E";
  const undoKey = isMac ? "⌘Z" : "Ctrl+Z";
  const redoKey = isMac ? "⇧⌘Z" : "Ctrl+Y";
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="preview" onkeydown={onKey}>
  <header class="bar">
    <span class="path" class:dirty={editing?.dirty} title={path}>{relativeTo(root, path)}</span>
    {#if editing?.dirty}<span class="dot" title="Unsaved changes">●</span>{/if}
    {#if file && !error && !editing}
      <span class="meta">
        {formatSize(file.size)}{#if file.truncated}&nbsp;· truncated to 2 MB{/if}
      </span>
    {/if}
    {#if (changed || view === "diff") && !editing}
      <div class="toggle" role="group" aria-label="Show">
        <button class:on={view === "file"} onclick={() => (view = "file")}>File</button>
        <button class:on={view === "diff"} onclick={() => (view = "diff")}>Changes</button>
      </div>
    {/if}
    {#if editing}
      <span class="history" role="group" aria-label="History">
        <button class="action icon" onclick={() => editor?.undo()} disabled={!history.undo} title="Undo ({undoKey})">
          ↶
        </button>
        <button class="action icon" onclick={() => editor?.redo()} disabled={!history.redo} title="Redo ({redoKey})">
          ↷
        </button>
      </span>
      <button
        class="action"
        onclick={() => save()}
        disabled={!editing.dirty || editing.saving}
        title="Save ({saveKey})"
      >
        Save
      </button>
      <button
        class="action"
        class:primary={!!waiting}
        onclick={stopEdit}
        title={waiting ? "Save and hand back (Esc)" : "Stop editing (Esc)"}
      >
        Done
      </button>
    {:else if editable}
      <button class="action" onclick={startEdit} title="Edit this file ({editKey}{vim ? ' or i' : ''})">Edit</button>
    {/if}
    <button class="close" onclick={close} title="Close preview (Esc)">×</button>
  </header>
  {#if waiting && !editing?.conflict}
    <div class="banner waiting">
      <span><strong>{waiting.label}</strong> is waiting for this file. Done saves it and hands it back.</span>
    </div>
  {/if}
  {#if editing?.conflict}
    <div class="banner">
      <span>{editing.conflict === "deleted" ? "This file was deleted on disk." : "This file changed on disk."}</span>
      {#if editing.conflict !== "deleted"}
        <button onclick={() => editing?.reload()}>Reload (discard my edits)</button>
      {/if}
      <button onclick={() => save(true)}>Overwrite</button>
    </div>
  {:else if editing && saveError}
    <div class="banner">Could not save: {saveError}</div>
  {:else if patchNote && kind === "markdown" && !editing}
    <div class="banner">
      <span>{patchNote}</span>
      <button onclick={() => (patchNote = null)}>OK</button>
    </div>
  {/if}
  <!-- Focusable so Esc can close the preview after clicking into it. -->
  <div class="scroll-host" class:fill={!!editing} bind:this={host} tabindex="-1">
    {#if editing}
      {#key editing.generation}
        <EditView
          bind:this={editor}
          {path}
          {vim}
          onhistory={(u, r) => (history = { undo: u, redo: r })}
          actions={vimActions}
          text={editing.text}
          onchange={(t) => editing && (editing.text = t)}
        />
      {/key}
    {:else if view === "diff"}
      <DiffView {root} {path} {version} />
    {:else if error}
      <p class="note">{missing ? "This file no longer exists." : error}</p>
    {:else if kind === "image"}
      <ImageView {path} {version} />
    {:else if kind === "pdf"}
      <PdfView {path} {version} />
    {:else if file?.binary}
      <p class="note">Binary file ({formatSize(file.size)}), not shown.</p>
    {:else if file && kind === "markdown"}
      <MarkdownView
        {path}
        text={file.text}
        {onopen}
        {changes}
        ontask={file.truncated ? undefined : ontask}
        onedit={file.truncated ? undefined : onedit}
      />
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
    height: calc(32px * var(--ui-scale));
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
  .path.dirty {
    font-style: italic;
  }
  .dot {
    margin-left: -8px;
    color: var(--muted);
    font-size: calc(10px * var(--ui-scale));
  }
  .meta {
    color: var(--muted);
    white-space: nowrap;
  }
  .toggle {
    display: flex;
    border: 1px solid var(--border);
    border-radius: 4px;
    overflow: hidden;
  }
  .toggle button,
  .action {
    height: calc(20px * var(--ui-scale));
    padding: 0 8px;
    border: 0;
    background: none;
    color: var(--muted);
    font-size: calc(12px * var(--ui-scale));
  }
  .toggle button.on {
    color: var(--fg);
    background: var(--selected);
  }
  .action {
    border-radius: 4px;
  }
  .toggle button:hover,
  .action:hover:not(:disabled) {
    color: var(--fg);
    background: var(--hover);
  }
  .action:disabled {
    opacity: 0.5;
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
    font-size: calc(16px * var(--ui-scale));
    line-height: 1;
  }
  .close:hover {
    color: var(--fg);
    background: var(--hover);
  }
  .banner.waiting {
    color: var(--fg);
    background: var(--selected);
  }
  .history {
    display: flex;
  }
  .action.icon {
    width: calc(24px * var(--ui-scale));
    padding: 0;
    font-size: calc(14px * var(--ui-scale));
  }
  .action:disabled {
    opacity: 0.4;
  }
  .action.primary {
    color: var(--fg);
    background: var(--selected);
  }
  .banner {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 6px 12px;
    background: var(--panel);
    border-bottom: 1px solid var(--border);
    color: var(--git-modified);
    flex: none;
  }
  .banner span {
    flex: 1;
  }
  .banner button {
    padding: 2px 10px;
    color: var(--fg);
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: 4px;
    font-size: calc(12px * var(--ui-scale));
  }
  .banner button:hover {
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
  /* The editor scrolls itself. */
  .scroll-host.fill {
    overflow: hidden;
  }
  .note {
    margin: 16px;
    color: var(--muted);
  }
</style>

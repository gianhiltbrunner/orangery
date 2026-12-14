<script lang="ts">
  import { ask } from "@tauri-apps/plugin-dialog";
  import { EditSession } from "./edit-session.svelte";
  import { git } from "./git-status.svelte";
  import { readText, writeText, type TextFile } from "./ipc";
  import { basename, kindOf, relativeTo } from "./paths";
  import CodeView from "./preview/CodeView.svelte";
  import DiffView from "./preview/DiffView.svelte";
  import EditView from "./preview/EditView.svelte";
  import ImageView from "./preview/ImageView.svelte";
  import MarkdownView from "./preview/MarkdownView.svelte";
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
  } = $props();

  const isMac = navigator.userAgent.includes("Mac");

  let host: HTMLDivElement;
  let file = $state<TextFile | null>(null);
  let error = $state<string | null>(null);
  let shownPath = "";
  /** Shown view: follows `mode` on every new file or request; the toggle overrides it. */
  let view = $derived.by(() => {
    path;
    request;
    return mode;
  });
  let edit = $state<EditSession | null>(null);
  let saveError = $state<string | null>(null);

  const kind = $derived(kindOf(path));
  const changed = $derived(git.status(path));
  const editing = $derived(edit?.path === path ? edit : null);
  const editable = $derived(
    (kind === "text" || kind === "markdown") && !!file && !file.binary && !file.truncated && view === "file",
  );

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
        if (edit?.path === p) edit.diskChanged(f);
      },
      (e) => {
        if (stale) return;
        error = String(e);
        if (edit?.path === p && error.includes("No such file")) edit.diskChanged("deleted");
      },
    );
    return () => (stale = true);
  });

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

  /** For the parent: true if nothing is unsaved or the user agreed to drop it. */
  export async function canLeave() {
    return !edit?.dirty || (await confirmDiscard(edit));
  }

  function startEdit() {
    if (!file || !editable) return;
    edit = new EditSession(path, file);
    saveError = null;
  }

  async function stopEdit() {
    if (edit?.dirty && !(await confirmDiscard(edit))) return;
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

  // Esc closes the preview (asking about unsaved edits); while editing, Esc
  // and Cmd/Ctrl+S belong to the editor.
  function onKey(e: KeyboardEvent) {
    if (!editing) {
      if (e.key === "Escape") {
        e.stopPropagation();
        close();
      }
      return;
    }
    if (e.key === "Escape") {
      e.stopPropagation();
      // CodeMirror handled it (e.g. closed its search panel).
      if (!e.defaultPrevented) stopEdit();
    } else if ((isMac ? e.metaKey : e.ctrlKey) && e.key.toLowerCase() === "s") {
      e.preventDefault();
      e.stopPropagation();
      save();
    }
  }

  const formatSize = (n: number) =>
    n < 1024 ? `${n} B` : n < 1024 ** 2 ? `${(n / 1024).toFixed(1)} KB` : `${(n / 1024 ** 2).toFixed(1)} MB`;
  const saveKey = isMac ? "⌘S" : "Ctrl+S";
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
      <button class="action" onclick={() => save()} disabled={!editing.dirty || editing.saving} title="Save ({saveKey})"
        >Save</button
      >
      <button class="action" onclick={stopEdit} title="Stop editing (Esc)">Done</button>
    {:else if editable}
      <button class="action" onclick={startEdit} title="Edit this file">Edit</button>
    {/if}
    <button class="close" onclick={close} title="Close preview (Esc)">×</button>
  </header>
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
  {/if}
  <!-- Focusable so Esc can close the preview after clicking into it. -->
  <div class="scroll-host" class:fill={!!editing} bind:this={host} tabindex="-1">
    {#if editing}
      {#key editing.generation}
        <EditView text={editing.text} onchange={(t) => editing && (editing.text = t)} />
      {/key}
    {:else if view === "diff"}
      <DiffView {root} {path} {version} />
    {:else if error}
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

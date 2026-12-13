<script lang="ts">
  import type { Changes } from "./changes.svelte";
  import { isInside, type Reveal } from "./reveal.svelte";
  import { listDir, type Entry } from "./ipc";
  import TreeNode from "./TreeNode.svelte";

  let {
    entry,
    depth,
    selected,
    changes,
    reveal,
    onselect,
  }: {
    entry: Entry;
    depth: number;
    selected: string | null;
    changes: Changes;
    reveal: Reveal;
    onselect: (path: string) => void;
  } = $props();

  let row: HTMLButtonElement;

  let open = $state(false);
  let children = $state<Entry[] | null>(null);
  let error = $state<string | null>(null);

  async function load() {
    try {
      children = await listDir(entry.path);
      error = null;
    } catch (e) {
      error = String(e);
    }
  }

  function toggle() {
    if (!entry.isDir) return onselect(entry.path);
    open = !open;
    if (open && children === null) load();
  }

  // Expand toward a revealed file; children run this too as they mount.
  $effect(() => {
    reveal.tick;
    const target = reveal.path;
    if (!target) return;
    if (entry.isDir && isInside(target, entry.path)) {
      if (!open) {
        open = true;
        if (children === null) load();
      }
    } else if (target === entry.path) {
      row.scrollIntoView({ block: "nearest" });
    }
  });

  // Re-list when the watcher reports a change directly inside this folder.
  // A closed folder just drops its cache and re-lists on next open.
  $effect(() => {
    changes.tick;
    if (!changes.dirs.has(entry.path)) return;
    if (open) load();
    else children = null;
  });
</script>

<button
  bind:this={row}
  class="row"
  class:selected={selected === entry.path}
  style:padding-left="{8 + depth * 12}px"
  onclick={toggle}
  title={entry.path}
>
  <span class="twisty">{entry.isDir ? (open ? "▾" : "▸") : ""}</span>
  <span class="name" class:dir={entry.isDir}>{entry.name}</span>
</button>
{#if open}
  {#if error}
    <div class="note" style:padding-left="{20 + (depth + 1) * 12}px">{error}</div>
  {:else if children}
    {#each children as child (child.path)}
      <TreeNode entry={child} depth={depth + 1} {selected} {changes} {reveal} {onselect} />
    {/each}
  {/if}
{/if}

<style>
  .row {
    display: flex;
    align-items: center;
    width: 100%;
    height: 22px;
    padding-right: 8px;
    border: 0;
    background: none;
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: default;
    white-space: nowrap;
  }
  .row:focus:not(:focus-visible) {
    outline: none;
  }
  .row:hover {
    background: var(--hover);
  }
  .row.selected {
    background: var(--selected);
  }
  .twisty {
    width: 12px;
    flex: none;
    color: var(--muted);
    font-size: 10px;
  }
  .name {
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .note {
    color: var(--muted);
    font-size: 12px;
  }
</style>

<script lang="ts">
  import { untrack } from "svelte";
  import type { Changes } from "./changes.svelte";
  import { git, statusLetter } from "./git-status.svelte";
  import { isInside, type Reveal } from "./reveal.svelte";
  import { listDir, type Entry } from "./ipc";
  import { fitLimit, tree, TREE_PAGE } from "./tree-state.svelte";
  import TreeNode from "./TreeNode.svelte";
  import ShowMore from "./TreeShowMore.svelte";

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
  // Replaced whole on every listing: no deep proxy over thousands of entries.
  let children = $state.raw<Entry[] | null>(null);
  /** Children rendered: big folders mount in pages. */
  let limit = $state(TREE_PAGE);
  const status = $derived(entry.isDir ? null : git.status(entry.path));
  const hasChanges = $derived(entry.isDir && git.dirs.has(entry.path));
  let error = $state<string | null>(null);

  /** Bumped per listing, so a slower earlier one can't overwrite a newer one. */
  let loads = 0;
  async function load() {
    const n = ++loads;
    try {
      const list = await listDir(entry.path);
      if (n !== loads) return;
      children = list;
      error = null;
    } catch (e) {
      if (n !== loads) return;
      error = String(e);
    }
  }

  // Counted while expanded, for the Collapse all button.
  $effect(() => {
    if (!open) return;
    untrack(() => tree.expanded++);
    return () => untrack(() => tree.expanded--);
  });

  // Collapse all: close on every new generation (not on mount).
  let generation = untrack(() => tree.generation);
  $effect(() => {
    const g = tree.generation;
    if (g === generation) return;
    generation = g;
    untrack(() => (open = false));
  });

  // A revealed file beyond the rendered page: render up to it.
  $effect(() => {
    reveal.tick;
    const list = children;
    if (list) untrack(() => (limit = fitLimit(list, limit, reveal.path)));
  });

  function toggle() {
    if (!entry.isDir) return onselect(entry.path);
    open = !open;
    if (open && children === null) load();
  }

  // Expand toward a revealed file; children run this too as they mount.
  // Only a new reveal request re-runs this: reading `open` here would reopen
  // the folder every time the user collapses it.
  $effect(() => {
    reveal.tick;
    const target = reveal.path;
    if (!target) return;
    untrack(() => {
      if (entry.isDir && isInside(target, entry.path)) {
        if (!open) {
          open = true;
          if (children === null) load();
        }
      } else if (target === entry.path) {
        row.scrollIntoView({ block: "nearest" });
      }
    });
  });

  // Re-list when the watcher reports a change directly inside this folder.
  // A closed folder just drops its cache and re-lists on next open. Runs per
  // change batch only, not again when the folder is toggled.
  $effect(() => {
    changes.tick;
    if (!changes.dirs.has(entry.path)) return;
    untrack(() => {
      if (open) load();
      else {
        loads++; // a listing still in flight is outdated too
        children = null;
      }
    });
  });
</script>

<button
  bind:this={row}
  class="row"
  aria-expanded={entry.isDir ? open : undefined}
  class:selected={selected === entry.path}
  style:padding-left="{6 + depth * 14}px"
  onclick={toggle}
  title={entry.path}
>
  <span class="twisty" class:open>
    {#if entry.isDir}
      <svg width="14" height="14" viewBox="0 0 16 16" aria-hidden="true">
        <path
          d="M6 4l4 4-4 4"
          fill="none"
          stroke="currentColor"
          stroke-width="1.6"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
      </svg>
    {/if}
  </span>
  <span class="name {status ?? ''}" class:dir={entry.isDir} class:changed={hasChanges}>{entry.name}</span>
  {#if status}
    <span class="git {status}" title={status}>{statusLetter[status]}</span>
  {:else if hasChanges}
    <span class="git dot" title="Contains changes">•</span>
  {/if}
</button>
{#if open}
  {#if error}
    <div class="note" style:padding-left="{24 + (depth + 1) * 14}px">{error}</div>
  {:else if children}
    {#each children.length > limit ? children.slice(0, limit) : children as child (child.path)}
      <TreeNode entry={child} depth={depth + 1} {selected} {changes} {reveal} {onselect} />
    {/each}
    {#if children.length > limit}
      <ShowMore hidden={children.length - limit} depth={depth + 1} onclick={() => (limit += TREE_PAGE)} />
    {/if}
  {/if}
{/if}

<style>
  .row {
    display: flex;
    align-items: center;
    width: 100%;
    height: calc(22px * var(--ui-scale));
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
    display: grid;
    place-items: center;
    width: 16px;
    margin-right: 2px;
    flex: none;
    color: var(--muted);
    transition: transform 0.1s ease;
  }
  .twisty.open {
    transform: rotate(90deg);
  }
  .name {
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .git {
    margin-left: auto;
    padding-left: 8px;
    font-size: calc(11px * var(--ui-scale));
    flex: none;
  }
  .modified,
  .renamed,
  .changed,
  .dot {
    color: var(--git-modified);
  }
  .added,
  .untracked {
    color: var(--git-added);
  }
  .deleted {
    color: var(--git-deleted);
  }
  .note {
    color: var(--muted);
    font-size: calc(12px * var(--ui-scale));
  }
</style>

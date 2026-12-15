<script lang="ts">
  import type { Changes } from "./changes.svelte";
  import { git } from "./git-status.svelte";
  import type { Reveal } from "./reveal.svelte";
  import { untrack } from "svelte";
  import { listDir, type Entry } from "./ipc";
  import { fitLimit, TREE_PAGE } from "./tree-state.svelte";
  import TreeNode from "./TreeNode.svelte";
  import ShowMore from "./TreeShowMore.svelte";

  let {
    root,
    selected,
    changes,
    reveal,
    onselect,
  }: {
    root: string;
    selected: string | null;
    changes: Changes;
    reveal: Reveal;
    onselect: (path: string) => void;
  } = $props();

  // Replaced whole on every listing: no deep proxy over thousands of entries.
  let entries = $state.raw<Entry[]>([]);
  let error = $state<string | null>(null);
  /** Rows rendered: big folders mount in pages. */
  let limit = $state(TREE_PAGE);

  /** Bumped per listing, so a slower earlier one can't overwrite a newer one. */
  let loads = 0;
  function load(dir: string) {
    const n = ++loads;
    listDir(dir).then(
      (list) => {
        if (n !== loads || dir !== root) return;
        entries = list;
        error = null;
      },
      (e) => {
        if (n !== loads || dir !== root) return;
        error = String(e);
      },
    );
  }

  // A revealed file beyond the rendered page: render up to it.
  $effect(() => {
    reveal.tick;
    const list = entries;
    untrack(() => (limit = fitLimit(list, limit, reveal.path)));
  });

  $effect(() => load(root));

  $effect(() => {
    changes.tick;
    if (changes.dirs.has(root)) load(root);
  });

  // Git status for the change markers: now, after commits/checkouts (inside
  // `git`), and coalesced after file changes rather than on every burst.
  $effect(() => git.open(root));
  let initial = true;
  $effect(() => {
    changes.tick;
    if (initial) initial = false;
    else git.schedule();
  });
</script>

<div class="tree">
  {#if error}
    <div class="note">{error}</div>
  {:else}
    {#each entries.length > limit ? entries.slice(0, limit) : entries as entry (entry.path)}
      <TreeNode {entry} depth={0} {selected} {changes} {reveal} {onselect} />
    {/each}
    {#if entries.length > limit}
      <ShowMore hidden={entries.length - limit} depth={0} onclick={() => (limit += TREE_PAGE)} />
    {/if}
  {/if}
</div>

<style>
  .tree {
    padding: 4px 0;
  }
  .note {
    padding: 8px;
    color: var(--muted);
  }
</style>

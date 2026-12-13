<script lang="ts">
  import type { Changes } from "./changes.svelte";
  import { git } from "./git-status.svelte";
  import type { Reveal } from "./reveal.svelte";
  import { listDir, type Entry } from "./ipc";
  import TreeNode from "./TreeNode.svelte";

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

  let entries = $state<Entry[]>([]);
  let error = $state<string | null>(null);

  function load(dir: string) {
    listDir(dir).then(
      (list) => {
        if (dir !== root) return;
        entries = list;
        error = null;
      },
      (e) => (error = String(e)),
    );
  }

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
    {#each entries as entry (entry.path)}
      <TreeNode {entry} depth={0} {selected} {changes} {reveal} {onselect} />
    {/each}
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

<script lang="ts">
  import { listDir, type Entry } from "./ipc";
  import TreeNode from "./TreeNode.svelte";

  let {
    root,
    selected,
    onselect,
  }: { root: string; selected: string | null; onselect: (path: string) => void } = $props();

  let entries = $state<Entry[]>([]);
  let error = $state<string | null>(null);

  $effect(() => {
    const dir = root;
    error = null;
    listDir(dir).then(
      (list) => dir === root && (entries = list),
      (e) => (error = String(e)),
    );
  });
</script>

<div class="tree">
  {#if error}
    <div class="note">{error}</div>
  {:else}
    {#each entries as entry (entry.path)}
      <TreeNode {entry} depth={0} {selected} {onselect} />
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

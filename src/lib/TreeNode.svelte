<script lang="ts">
  import { listDir, type Entry } from "./ipc";
  import TreeNode from "./TreeNode.svelte";

  let {
    entry,
    depth,
    selected,
    onselect,
  }: { entry: Entry; depth: number; selected: string | null; onselect: (path: string) => void } =
    $props();

  let open = $state(false);
  let children = $state<Entry[] | null>(null);
  let error = $state<string | null>(null);

  async function toggle() {
    if (!entry.isDir) return onselect(entry.path);
    open = !open;
    if (open && children === null) {
      try {
        children = await listDir(entry.path);
      } catch (e) {
        error = String(e);
      }
    }
  }
</script>

<button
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
      <TreeNode entry={child} depth={depth + 1} {selected} {onselect} />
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

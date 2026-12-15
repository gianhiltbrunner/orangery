<script lang="ts">
  import { TREE_PAGE } from "./tree-state.svelte";

  let { hidden, depth, onclick }: { hidden: number; depth: number; onclick: () => void } = $props();
</script>

<!-- A big folder's rows beyond the first pages: mounted on request. -->
<button class="more" style:padding-left="{24 + depth * 14}px" {onclick}>
  Show {Math.min(hidden, TREE_PAGE)} more ({hidden} not shown)
</button>

<style>
  .more {
    display: block;
    width: 100%;
    height: calc(22px * var(--ui-scale));
    border: 0;
    background: none;
    color: var(--muted);
    font: inherit;
    font-size: calc(12px * var(--ui-scale));
    text-align: left;
    cursor: default;
  }
  .more:hover {
    color: var(--fg);
    background: var(--hover);
  }
</style>

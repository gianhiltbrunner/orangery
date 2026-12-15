<script lang="ts">
  import { shortcutGroups } from "../shortcuts";
</script>

<h3>Shortcuts</h3>
{#each shortcutGroups() as g (g.group)}
  <h4>{g.group}</h4>
  <dl class="keys">
    {#each g.keys as [keys, what] (keys)}
      <dt><kbd>{keys}</kbd></dt>
      <dd>{what}</dd>
    {/each}
  </dl>
{/each}

<style>
  .keys {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: 5px 16px;
    margin: 0;
  }
  .keys dd {
    margin: 0;
  }
  .keys kbd {
    padding: 1px 6px;
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 4px;
    font: calc(12px * var(--ui-scale)) var(--mono);
    white-space: pre;
  }
</style>

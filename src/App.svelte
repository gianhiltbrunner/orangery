<script lang="ts">
  // Placeholder three-pane shell; see docs/HANDOVER.md, MVP step 1.
</script>

<main class="layout">
  <aside class="tree">File tree</aside>
  <section class="preview">Preview</section>
  <section class="terminal">Terminal</section>
</main>

<style>
  .layout {
    display: grid;
    grid-template-columns: 260px 1fr;
    grid-template-rows: 1fr 300px;
    height: 100%;
  }
  .tree {
    grid-row: 1 / span 2;
    background: var(--panel);
    border-right: 1px solid var(--border);
  }
  .terminal {
    border-top: 1px solid var(--border);
  }
  .tree,
  .preview,
  .terminal {
    padding: 8px;
    color: var(--muted);
    overflow: auto;
  }
</style>

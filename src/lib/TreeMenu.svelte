<script module lang="ts">
  /** Where the tree's right-click menu opened: on a row (`path`), or on its empty area (`path` null). */
  export type TreeMenuAt = { x: number; y: number; path: string | null; dir: string; isDir: boolean };
</script>

<script lang="ts">
  let {
    at,
    root,
    isMac,
    onnewfile,
    onsend,
    oncopy,
    ondelete,
  }: {
    at: TreeMenuAt;
    root: string | null;
    isMac: boolean;
    onnewfile: (dir: string) => void;
    onsend: (path: string) => void;
    oncopy: (text: string) => void;
    ondelete: (path: string, isDir: boolean) => void;
  } = $props();
</script>

<div class="ctx" role="menu" style:left="{at.x}px" style:top="{at.y}px">
  <button role="menuitem" onclick={() => onnewfile(at.dir)}>
    New file… <kbd>{isMac ? "⌘N" : "Ctrl+Shift+N"}</kbd>
  </button>
  {#if at.path}
    {@const path = at.path}
    <hr />
    <button role="menuitem" onclick={() => onsend(path)}>
      Send to session <kbd>{isMac ? "⌘L" : ""}</kbd>
    </button>
    <button role="menuitem" onclick={() => oncopy(path)}>Copy path</button>
    {#if root}
      <button role="menuitem" onclick={() => oncopy(path.slice(root.length + 1))}>Copy relative path</button>
    {/if}
    <hr />
    <button role="menuitem" onclick={() => ondelete(path, at.isDir)}>
      Delete… <kbd>{isMac ? "⌘⌫" : "Del"}</kbd>
    </button>
  {/if}
</div>

<style>
  .ctx {
    position: fixed;
    z-index: 30;
    min-width: 190px;
    padding: 4px;
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: 6px;
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.3);
  }
  .ctx button {
    display: flex;
    justify-content: space-between;
    width: 100%;
    padding: 5px 8px;
    border: 0;
    border-radius: 4px;
    background: none;
    color: inherit;
    text-align: left;
  }
  .ctx button:hover {
    background: var(--selected);
  }
  .ctx kbd {
    margin-left: 6px;
    color: var(--muted);
    font: inherit;
    font-size: calc(11px * var(--ui-scale));
  }
  .ctx hr {
    border: 0;
    border-top: 1px solid var(--border);
    margin: 4px 0;
  }
</style>

<script lang="ts">
  import { basename, relativeTo } from "../paths";
  import type { Workspace } from "./workspace.svelte";

  /** The "new file" prompt (⌘N, the tree's menu): shown while `ws.newFile` is set. */
  let { ws }: { ws: Workspace } = $props();
</script>

{#if ws.newFile}
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div
    class="backdrop"
    onclick={(e) => e.target === e.currentTarget && (ws.newFile = null)}
    onkeydown={(e) => e.key === "Escape" && (ws.newFile = null)}
  >
    <form class="newfile" onsubmit={(e) => (e.preventDefault(), ws.createNewFile())}>
      <label for="newfile-name">
        New file in <strong>
          {ws.root && ws.newFile.dir !== ws.root ? relativeTo(ws.root, ws.newFile.dir) : basename(ws.newFile.dir)}
        </strong>
      </label>
      <!-- svelte-ignore a11y_autofocus -->
      <input
        id="newfile-name"
        bind:value={ws.newFile.name}
        oninput={() => ws.newFile && (ws.newFile.error = null)}
        placeholder="name.ts, or folder/name.ts"
        autofocus
        spellcheck="false"
        autocapitalize="off"
        autocomplete="off"
      />
      {#if ws.newFile.error}<p class="error">{ws.newFile.error}</p>{/if}
      <p class="hint">Enter creates it and opens it for editing · Esc cancels</p>
    </form>
  </div>
{/if}

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 40;
    display: flex;
    justify-content: center;
    align-items: flex-start;
    padding-top: 15vh;
    background: rgba(0, 0, 0, 0.15);
  }
  .newfile {
    width: min(420px, calc(100vw - 32px));
    padding: 12px;
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: 8px;
    box-shadow: 0 12px 32px rgba(0, 0, 0, 0.3);
  }
  .newfile label {
    display: block;
    margin-bottom: 8px;
    color: var(--muted);
  }
  .newfile label strong {
    color: var(--fg);
    font-weight: 500;
  }
  .newfile input {
    box-sizing: border-box;
    width: 100%;
    padding: 6px 8px;
    color: var(--fg);
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 5px;
    font-family: var(--mono);
    outline: none;
  }
  .newfile input:focus {
    border-color: var(--link);
  }
  .newfile .error {
    margin: 8px 0 0;
    color: var(--git-deleted);
  }
  .newfile .hint {
    margin: 8px 0 0;
    color: var(--muted);
    font-size: calc(11px * var(--ui-scale));
  }
</style>

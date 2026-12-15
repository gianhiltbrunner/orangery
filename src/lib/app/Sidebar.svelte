<script lang="ts">
  import type { Changes } from "../changes.svelte";
  import FileTree from "../FileTree.svelte";
  import { newWindow } from "../ipc";
  import type { Reveal } from "../reveal.svelte";
  import type { SessionStore } from "../session-store.svelte";
  import { shortcutLabel } from "../shortcuts";
  import { tree } from "../tree-state.svelte";
  import Workspaces from "../Workspaces.svelte";
  import Worktrees from "../Worktrees.svelte";
  import type { Workspace } from "./workspace.svelte";

  /** The left column: folder switcher, worktrees and the file tree (or the rail when hidden). */
  let {
    ws,
    store,
    changes,
    reveal,
    hidden,
    width,
    elsewhere,
    onpick,
    ontoggle,
    oncontextmenu,
    onkeydown,
  }: {
    ws: Workspace;
    store: SessionStore;
    changes: Changes;
    reveal: Reveal;
    hidden: boolean;
    width: number;
    /** A session in another folder needs the user: flagged on the rail. */
    elsewhere: boolean;
    onpick: () => void;
    ontoggle: () => void;
    oncontextmenu: (e: MouseEvent) => void;
    onkeydown: (e: KeyboardEvent) => void;
  } = $props();

  const treeKey = shortcutLabel("toggleTree");
</script>

{#snippet sidebarIcon()}
  <svg
    width="15"
    height="15"
    viewBox="0 0 16 16"
    fill="none"
    stroke="currentColor"
    stroke-width="1.3"
    aria-hidden="true"
  >
    <rect x="1.5" y="2.5" width="13" height="11" rx="1.5" />
    <line x1="6" y1="2.5" x2="6" y2="13.5" />
  </svg>
{/snippet}

{#if hidden}
  <nav class="rail">
    <button class="icon" onclick={ontoggle} title="Show files ({treeKey})">
      {@render sidebarIcon()}
      {#if elsewhere}<span class="flag" title="Another folder needs you"></span>{/if}
    </button>
  </nav>
{/if}
<!-- Hidden rather than unmounted, so expanded folders survive a toggle.
     Its keys come from the focused rows (buttons) inside it. -->
<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<aside class="sidebar" class:hidden style:width="{width}px" {oncontextmenu} {onkeydown}>
  <header class="bar">
    <Workspaces
      {store}
      root={ws.root}
      onswitch={(p) => ws.setRoot(p)}
      onopen={onpick}
      onnewwindow={() => newWindow().catch(() => {})}
    />
    {#if ws.root}
      <button
        class="icon"
        onclick={() => tree.collapseAll()}
        disabled={tree.expanded === 0}
        title="Collapse all"
        aria-label="Collapse all"
      >
        <svg
          width="15"
          height="15"
          viewBox="0 0 16 16"
          fill="none"
          stroke="currentColor"
          stroke-width="1.3"
          stroke-linecap="round"
          stroke-linejoin="round"
          aria-hidden="true"
        >
          <path d="M5 2.5l3 3 3-3M5 13.5l3-3 3 3" />
          <line x1="2.5" y1="8" x2="13.5" y2="8" />
        </svg>
      </button>
    {/if}
    <button class="icon" onclick={ontoggle} title="Hide files ({treeKey})">{@render sidebarIcon()}</button>
  </header>
  <Worktrees {store} root={ws.root} onswitch={(p) => ws.setRoot(p)} />
  <div class="scroll">
    {#if ws.root}
      {#key ws.root}
        <FileTree root={ws.root} selected={ws.selected} {changes} {reveal} onselect={(p) => ws.selectFile(p)} />
      {/key}
    {:else if ws.ready}
      <div class="empty">
        <button class="open" onclick={onpick}>
          <span>Open folder…</span><kbd>{shortcutLabel("openFolder")}</kbd>
        </button>
      </div>
    {/if}
  </div>
</aside>

<style>
  .sidebar {
    display: flex;
    flex-direction: column;
    flex: none;
    background: var(--panel);
    min-width: 0;
  }
  .bar {
    display: flex;
    align-items: center;
    gap: 8px;
    height: calc(32px * var(--ui-scale));
    padding: 0 8px 0 12px;
    border-bottom: 1px solid var(--border);
    flex: none;
  }
  .sidebar.hidden {
    display: none;
  }
  .icon {
    display: grid;
    place-items: center;
    width: 24px;
    height: 24px;
    padding: 0;
    border: 0;
    border-radius: 4px;
    background: none;
    color: var(--muted);
  }
  .icon:hover:not(:disabled) {
    color: var(--fg);
    background: var(--hover);
  }
  .icon:disabled {
    opacity: 0.4;
  }
  .rail .icon {
    position: relative;
  }
  .flag {
    position: absolute;
    top: 2px;
    right: 2px;
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: #d29922;
  }
  .rail {
    flex: none;
    width: 32px;
    padding-top: 4px;
    display: flex;
    flex-direction: column;
    align-items: center;
    background: var(--panel);
    border-right: 1px solid var(--border);
  }
  .scroll {
    flex: 1;
    overflow: auto;
  }
  .empty {
    display: grid;
    place-items: center;
    height: 100%;
  }
  /* Like a row of the session menu (Sessions.svelte), on its own card. */
  .empty .open {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 9px 12px;
    color: var(--fg);
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: 6px;
    box-shadow: 0 4px 16px rgba(0, 0, 0, 0.12);
  }
  .empty .open:hover {
    background: var(--selected);
  }
  .empty .open kbd {
    color: var(--muted);
    font: inherit;
    font-size: calc(11px * var(--ui-scale));
  }
</style>

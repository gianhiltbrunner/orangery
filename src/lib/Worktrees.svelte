<script lang="ts">
  import { listen } from "@tauri-apps/api/event";
  import { gitWorktrees } from "./ipc";
  import { basename } from "./paths";
  import type { SessionStore } from "./session-store.svelte";
  import { orderWorktrees, worktreeLabel, worktreeSummary, type Worktree } from "./worktree-list";

  // Switches between the open repository's git worktrees (agents often work
  // in one next to the main checkout). Picking one opens it as the folder,
  // with its own session tabs. Shown only when there is more than one.
  let {
    store,
    root,
    onswitch,
  }: {
    store: SessionStore;
    root: string | null;
    onswitch: (folder: string) => void;
  } = $props();

  let list = $state<Worktree[]>([]);
  let open = $state(false);

  const entries = $derived(orderWorktrees(list, store.list, root));
  const current = $derived(entries.find((e) => e.current));
  /** Other work trees with open sessions. */
  const activeElsewhere = $derived(entries.filter((e) => !e.current && e.sessions > 0));

  async function refresh(folder: string | null) {
    if (!folder) return void (list = []);
    try {
      const next = await gitWorktrees();
      if (folder === root) list = next;
    } catch {
      if (folder === root) list = [];
    }
  }

  // Reload for each folder, and when git changes (worktree added or removed).
  $effect(() => {
    const folder = root;
    list = [];
    refresh(folder);
    let timer: ReturnType<typeof setTimeout> | undefined;
    const unlisten = listen("git-changed", () => {
      clearTimeout(timer);
      timer = setTimeout(() => refresh(folder), 300);
    });
    return () => {
      clearTimeout(timer);
      unlisten.then((f) => f());
    };
  });

  function toggle(e: MouseEvent) {
    e.stopPropagation();
    open = !open;
    if (open) refresh(root);
  }

  function pick(path: string) {
    open = false;
    if (path !== root) onswitch(path);
  }
</script>

<svelte:window onclick={() => (open = false)} />

{#if list.length > 1}
  <div class="worktrees">
    <button
      class="current"
      title={current ? `${current.path}\nSwitch worktree` : "Switch worktree"}
      aria-haspopup="menu"
      aria-expanded={open}
      onclick={toggle}
    >
      <svg class="branch" width="12" height="12" viewBox="0 0 16 16" aria-hidden="true">
        <g fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round">
          <circle cx="4.5" cy="3.5" r="1.75" />
          <circle cx="4.5" cy="12.5" r="1.75" />
          <circle cx="11.5" cy="5.5" r="1.75" />
          <path d="M4.5 5.25v5.5M11.5 7.25c0 2.5-3 2.5-6.2 4" />
        </g>
      </svg>
      <span class="label">{current ? worktreeLabel(current) : "Worktrees"}</span>
      <svg class="caret" width="12" height="12" viewBox="0 0 16 16" aria-hidden="true">
        <path
          d="M4 6l4 4 4-4"
          fill="none"
          stroke="currentColor"
          stroke-width="1.6"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
      </svg>
      {#if activeElsewhere.length}
        <span
          class="active-count"
          class:attention={activeElsewhere.some((e) => e.attention > 0)}
          title="{activeElsewhere.length} other worktree{activeElsewhere.length === 1 ? ' has' : 's have'} sessions"
        >
          <span class="dot"></span>{activeElsewhere.length}
        </span>
      {/if}
    </button>

    {#if open}
      <div class="menu" role="menu" aria-label="Worktrees">
        {#each entries as w, i (w.path)}
          {#if i > 0 && w.sessions === 0 && entries[i - 1].sessions > 0}<hr />{/if}
          <button
            role="menuitem"
            class:on={w.current}
            class:active={w.sessions > 0}
            title={w.path}
            onclick={() => pick(w.path)}
          >
            <span class="dot" class:live={w.sessions > 0} class:busy={w.busy > 0} class:attention={w.attention > 0}
            ></span>
            <span class="text">
              <span class="wname">
                {worktreeLabel(w)}
                {#if w.main}<span class="tag">main checkout</span>{/if}
              </span>
              <span class="meta">{basename(w.path)} · {worktreeSummary(w)}</span>
            </span>
          </button>
        {/each}
      </div>
    {/if}
  </div>
{/if}

<style>
  .worktrees {
    position: relative;
    display: flex;
    align-items: center;
    height: calc(26px * var(--ui-scale));
    padding: 0 8px 0 12px;
    border-bottom: 1px solid var(--border);
    flex: none;
  }
  .current {
    display: flex;
    align-items: center;
    gap: 5px;
    max-width: 100%;
    padding: 2px 6px;
    margin-left: -6px;
    border: 0;
    border-radius: 4px;
    background: none;
    color: var(--muted);
    font-size: calc(12px * var(--ui-scale));
  }
  .current:hover {
    color: var(--fg);
    background: var(--hover);
  }
  .branch,
  .caret {
    flex: none;
  }
  .label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .active-count {
    display: flex;
    align-items: center;
    gap: 4px;
    margin-left: 4px;
    color: var(--git-added);
    font-size: calc(11px * var(--ui-scale));
  }
  .active-count .dot {
    border: 0;
    background: var(--git-added);
  }
  .active-count.attention {
    color: #d29922;
  }
  .active-count.attention .dot {
    background: #d29922;
  }
  .menu {
    position: absolute;
    top: calc(100% + 2px);
    left: 6px;
    z-index: 20;
    width: 280px;
    max-height: 60vh;
    overflow: auto;
    padding: 4px;
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: 6px;
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.3);
  }
  .menu button {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    padding: 5px 8px;
    border: 0;
    border-radius: 4px;
    background: none;
    color: inherit;
    text-align: left;
  }
  .menu button:hover {
    background: var(--hover);
  }
  .menu button.on {
    background: var(--selected);
  }
  .menu button.active .wname {
    color: var(--git-added);
  }
  .text {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }
  .wname {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .tag {
    margin-left: 4px;
    color: var(--muted);
    font-size: calc(11px * var(--ui-scale));
  }
  .meta {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--muted);
    font-size: calc(11px * var(--ui-scale));
  }
  .dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    flex: none;
    border: 1px solid var(--muted);
    box-sizing: border-box;
  }
  .dot.live {
    border: 0;
    background: var(--git-added);
  }
  .dot.busy {
    animation: pulse 1s ease-in-out infinite;
  }
  .dot.attention {
    background: #d29922;
  }
  @keyframes pulse {
    50% {
      opacity: 0.4;
    }
  }
  hr {
    border: 0;
    border-top: 1px solid var(--border);
    margin: 4px 0;
  }
</style>

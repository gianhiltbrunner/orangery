<script lang="ts">
  import { basename } from "./paths";
  import type { SessionStore } from "./session-store.svelte";

  // The folder name in the sidebar header doubles as a switcher between
  // folders. Each folder keeps its own session tabs, which keep running
  // while another folder is shown.
  let {
    store,
    root,
    onswitch,
    onopen,
    onnewwindow,
  }: {
    store: SessionStore;
    root: string | null;
    onswitch: (folder: string) => void;
    onopen: () => void;
    /** Opens another window (its own folder and tabs). */
    onnewwindow?: () => void;
  } = $props();

  let open = $state(false);

  interface Workspace {
    folder: string;
    total: number;
    busy: number;
    attention: number;
  }

  const workspaces = $derived.by(() => {
    const map = new Map<string, Workspace>();
    if (root) map.set(root, { folder: root, total: 0, busy: 0, attention: 0 });
    for (const s of store.list) {
      if (!s.folder) continue;
      const w = map.get(s.folder) ?? { folder: s.folder, total: 0, busy: 0, attention: 0 };
      w.total++;
      if (s.status === "busy") w.busy++;
      if (s.status === "attention") w.attention++;
      map.set(s.folder, w);
    }
    return [...map.values()];
  });

  const recents = $derived(store.recents.filter((r) => !workspaces.some((w) => w.folder === r)));
  const elsewhere = $derived(workspaces.filter((w) => w.folder !== root && w.attention > 0).length);

  function pick(folder: string) {
    open = false;
    if (folder !== root) onswitch(folder);
  }

  function summary(w: Workspace) {
    if (!w.total) return "no sessions";
    const parts = [`${w.total} session${w.total === 1 ? "" : "s"}`];
    if (w.busy) parts.push(`${w.busy} working`);
    if (w.attention) parts.push(`${w.attention} need${w.attention === 1 ? "s" : ""} you`);
    return parts.join(" · ");
  }
</script>

<svelte:window onclick={() => (open = false)} />

<div class="switcher">
  <button
    class="current"
    title={root ? `${root}\nSwitch folder` : "Open or switch folder"}
    aria-haspopup="menu"
    aria-expanded={open}
    onclick={(e) => (e.stopPropagation(), (open = !open))}
  >
    <span class="name">{root ? basename(root) : "No folder"}</span>
    {#if elsewhere}
      <span class="flag" title={elsewhere === 1 ? "1 other folder needs you" : `${elsewhere} other folders need you`}
      ></span>
    {/if}
    <svg class="caret" width="14" height="14" viewBox="0 0 16 16" aria-hidden="true">
      <path
        d="M4 6l4 4 4-4"
        fill="none"
        stroke="currentColor"
        stroke-width="1.6"
        stroke-linecap="round"
        stroke-linejoin="round"
      />
    </svg>
  </button>

  {#if open}
    <div class="menu" role="menu">
      <div class="heading">Folders</div>
      {#each workspaces as w (w.folder)}
        <button role="menuitem" class:on={w.folder === root} onclick={() => pick(w.folder)} title={w.folder}>
          <span class="dot" class:busy={w.busy > 0} class:attention={w.attention > 0}></span>
          <span class="text">
            <span class="wname">{basename(w.folder)}</span>
            <span class="meta">{summary(w)}</span>
          </span>
        </button>
      {/each}
      {#if recents.length}
        <div class="heading">Recent</div>
        {#each recents as r (r)}
          <button role="menuitem" onclick={() => pick(r)} title={r}>
            <span class="dot none"></span>
            <span class="text"><span class="wname">{basename(r)}</span></span>
          </button>
        {/each}
      {/if}
      <hr />
      <button role="menuitem" onclick={() => ((open = false), onopen())}>
        <span class="dot none"></span><span class="text"><span class="wname">Open folder…</span></span>
      </button>
      {#if onnewwindow}
        <button role="menuitem" onclick={() => ((open = false), onnewwindow())}>
          <span class="dot none"></span><span class="text"><span class="wname">New window</span></span>
        </button>
      {/if}
    </div>
  {/if}
</div>

<style>
  .switcher {
    position: relative;
    flex: 1;
    min-width: 0;
  }
  .current {
    display: flex;
    align-items: center;
    gap: 6px;
    max-width: 100%;
    padding: 3px 6px;
    margin-left: -6px;
    border: 0;
    border-radius: 4px;
    background: none;
    color: inherit;
    font-weight: 600;
  }
  .current:hover {
    background: var(--hover);
  }
  .name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .caret {
    flex: none;
    color: var(--muted);
  }
  .flag {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: #d29922;
    flex: none;
  }
  .menu {
    position: absolute;
    top: calc(100% + 4px);
    left: -6px;
    z-index: 20;
    width: 260px;
    max-height: 60vh;
    overflow: auto;
    padding: 4px;
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: 6px;
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.3);
  }
  .heading {
    padding: 6px 8px 2px;
    color: var(--muted);
    font-size: calc(11px * var(--ui-scale));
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
  .meta {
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
  .dot.none {
    border-color: transparent;
  }
  .dot.busy {
    border: 0;
    background: var(--link);
  }
  .dot.attention {
    border: 0;
    background: #d29922;
  }
  hr {
    border: 0;
    border-top: 1px solid var(--border);
    margin: 4px 0;
  }
</style>

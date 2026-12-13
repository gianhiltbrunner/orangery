<script lang="ts">
  import { onMount } from "svelte";
  import { ask } from "@tauri-apps/plugin-dialog";
  import type { Profile, Settings } from "./settings.svelte";
  import Terminal from "./Terminal.svelte";
  import { appearance } from "./theme.svelte";

  let {
    folder,
    settings,
    onsettings,
  }: { folder: string; settings: Settings; onsettings: () => void } = $props();

  type Status = "busy" | "idle" | "attention" | "exited";

  interface Session {
    key: number;
    /** Snapshot, so editing profiles never changes a running tab. */
    profile: Omit<Profile, "id">;
    folder: string;
    /** Set by the user; wins over the terminal title. */
    name: string;
    title: string;
    status: Status;
    lastOutput: number;
  }

  /** Output quieter than this counts as idle (agent done or waiting). */
  const IDLE_MS = 1500;
  const isMac = navigator.userAgent.includes("Mac");

  let sessions = $state<Session[]>([]);
  let active = $state<number | null>(null);
  let menuOpen = $state(false);
  let editing = $state<number | null>(null);
  let draft = $state("");
  let nextKey = 1;

  export function add(profile: Profile) {
    const s: Session = {
      key: nextKey++,
      profile: { name: profile.name, command: profile.command },
      folder,
      name: "",
      title: "",
      status: "idle",
      lastOutput: 0,
    };
    sessions.push(s);
    active = s.key;
    menuOpen = false;
  }

  async function close(s: Session) {
    if (s.status !== "exited" && s.profile.command) {
      const ok = await ask(`Close "${label(s)}"? ${s.profile.name} will be stopped.`, {
        title: "Close session",
        kind: "warning",
      });
      if (!ok) return;
    }
    const i = sessions.findIndex((x) => x.key === s.key);
    sessions.splice(i, 1);
    if (active === s.key) active = sessions[Math.min(i, sessions.length - 1)]?.key ?? null;
  }

  function select(s: Session) {
    active = s.key;
    if (s.status === "attention") s.status = "idle";
  }

  const find = (key: number) => sessions.find((s) => s.key === key);

  function output(key: number) {
    const s = find(key);
    if (!s || s.status === "exited") return;
    s.lastOutput = performance.now();
    if (s.status !== "busy") s.status = "busy";
  }

  function flag(key: number) {
    const s = find(key);
    if (s && s.key !== active && s.status !== "exited") s.status = "attention";
  }

  // Drop leading spinner glyphs that agents put in their terminal titles.
  const label = (s: Session) =>
    s.name || s.title.replace(/^[^\p{L}\p{N}]+\s*/u, "") || s.profile.name;

  function startRename(s: Session) {
    editing = s.key;
    draft = label(s);
  }

  function finishRename(s: Session, commit: boolean) {
    if (editing !== s.key) return;
    // An empty name goes back to the automatic title.
    if (commit) s.name = draft.trim();
    editing = null;
  }

  function focusSelect(el: HTMLInputElement) {
    el.focus();
    el.select();
  }
  const badge = (p: { name: string; command: string }) =>
    p.command ? (p.name.trim()[0] ?? "?").toUpperCase() : "$";

  /** App-wide shortcuts, also used so xterm lets them through. */
  export function isShortcut(e: KeyboardEvent) {
    if (e.type !== "keydown") return false;
    const mod = isMac ? e.metaKey && !e.ctrlKey : e.ctrlKey && e.shiftKey;
    return mod && (/^Key[TOB]$|^Digit[1-9]$/.test(e.code) || (!isMac && e.code === "Comma"));
  }

  export function onKey(e: KeyboardEvent) {
    if (!isShortcut(e)) return false;
    if (e.code === "KeyT") {
      const first = settings.profiles[0];
      if (first) add(first);
    } else if (e.code === "Comma") {
      onsettings();
    } else if (e.code.startsWith("Digit")) {
      const s = sessions[Number(e.code.slice(5)) - 1];
      if (s) select(s);
    } else return false;
    e.preventDefault();
    return true;
  }

  onMount(() => {
    const startup = settings.profile(settings.startup);
    if (startup) add(startup);
    const timer = setInterval(() => {
      const now = performance.now();
      for (const s of sessions) {
        if (s.status === "busy" && now - s.lastOutput > IDLE_MS) {
          s.status = s.key === active ? "idle" : "attention";
        }
      }
    }, 500);
    return () => clearInterval(timer);
  });

  const statusText: Record<Status, string> = {
    busy: "Working",
    idle: "Idle",
    attention: "Finished or waiting for input",
    exited: "Exited",
  };
  const mod = isMac ? "⌘" : "Ctrl+Shift+";
</script>

<svelte:window onclick={() => (menuOpen = false)} />

<div class="sessions">
  <div class="tabs" role="tablist">
    {#each sessions as s, i (s.key)}
      <div
        class="tab"
        class:active={s.key === active}
        role="tab"
        tabindex="0"
        aria-selected={s.key === active}
        title="{label(s)} — {s.profile.command || 'shell'} in {s.folder} · {statusText[s.status]}{i < 9 ? ` (${mod}${i + 1})` : ''} · double-click to rename"
        onclick={() => select(s)}
        ondblclick={() => startRename(s)}
        onkeydown={(e) => e.key === "Enter" && select(s)}
        onauxclick={(e) => e.button === 1 && close(s)}
      >
        <span class="dot {s.status}"></span>
        <span class="badge">{badge(s.profile)}</span>
        {#if editing === s.key}
          <input
            class="rename"
            bind:value={draft}
            use:focusSelect
            placeholder={s.profile.name}
            aria-label="Session name"
            spellcheck="false"
            onclick={(e) => e.stopPropagation()}
            ondblclick={(e) => e.stopPropagation()}
            onkeydown={(e) => {
              e.stopPropagation();
              if (e.key === "Enter") finishRename(s, true);
              else if (e.key === "Escape") finishRename(s, false);
            }}
            onblur={() => finishRename(s, true)}
          />
        {:else}
          <span class="label">{label(s)}</span>
        {/if}
        <button class="x" title="Close" onclick={(e) => (e.stopPropagation(), close(s))}>×</button>
      </div>
    {/each}
    <div class="menu-anchor">
      <button
        class="new"
        title="New session"
        aria-haspopup="menu"
        aria-expanded={menuOpen}
        onclick={(e) => (e.stopPropagation(), (menuOpen = !menuOpen))}
      >
        +
      </button>
    </div>
  </div>

  {#if menuOpen}
    <div class="menu" role="menu">
      {#each settings.profiles as p, i (p.id)}
        <button role="menuitem" onclick={() => add(p)}>
          <span class="badge">{badge(p)}</span>
          <span class="name">{p.name}</span>
          <span class="cmd">{p.command || "shell"}</span>
          {#if i === 0}<kbd>{mod}T</kbd>{/if}
        </button>
      {/each}
      <hr />
      <button role="menuitem" onclick={onsettings}>
        <span class="badge"></span><span class="name">Settings…</span>
        <kbd>{mod},</kbd>
      </button>
    </div>
  {/if}

  <div class="panes">
    {#each sessions as s (s.key)}
      <div class="pane" class:hidden={s.key !== active}>
        <Terminal
          active={s.key === active}
          dark={appearance.dark}
          fontSize={settings.terminalFontSize}
          command={s.profile.command || null}
          {isShortcut}
          onoutput={() => output(s.key)}
          onbell={() => flag(s.key)}
          ontitle={(t) => (s.title = t)}
          onexit={() => (s.status = "exited")}
        />
      </div>
    {/each}
    {#if sessions.length === 0}
      <div class="empty">
        {#each settings.profiles as p (p.id)}
          <button onclick={() => add(p)}>New {p.name} session</button>
        {/each}
        {#if settings.profiles.length === 0}
          <button onclick={onsettings}>Add a session profile</button>
        {/if}
      </div>
    {/if}
  </div>
</div>

<style>
  .sessions {
    display: flex;
    flex-direction: column;
    height: 100%;
  }
  .tabs {
    display: flex;
    align-items: stretch;
    height: 30px;
    flex: none;
    overflow-x: auto;
    background: var(--panel);
    border-bottom: 1px solid var(--border);
    scrollbar-width: none;
  }
  .tab {
    display: flex;
    align-items: center;
    gap: 6px;
    max-width: 220px;
    padding: 0 4px 0 10px;
    border-right: 1px solid var(--border);
    color: var(--muted);
    cursor: default;
    white-space: nowrap;
    flex: none;
  }
  .tab.active {
    background: var(--term-bg);
    color: var(--fg);
  }
  .rename {
    width: 120px;
    font: inherit;
    color: var(--fg);
    background: var(--bg);
    border: 1px solid var(--link);
    border-radius: 3px;
    padding: 1px 4px;
    outline: none;
  }
  .label {
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .badge {
    font-size: 10px;
    font-weight: 600;
    opacity: 0.7;
    min-width: 8px;
    text-align: center;
  }
  .dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    flex: none;
    background: transparent;
    border: 1px solid var(--muted);
    box-sizing: border-box;
  }
  .dot.busy {
    border: 0;
    background: var(--link);
    animation: pulse 1s ease-in-out infinite;
  }
  .dot.attention {
    border: 0;
    background: #d29922;
  }
  .dot.exited {
    border-style: dashed;
    opacity: 0.5;
  }
  @keyframes pulse {
    50% {
      opacity: 0.3;
    }
  }
  .x {
    border: 0;
    background: none;
    color: inherit;
    width: 18px;
    height: 18px;
    border-radius: 4px;
    line-height: 1;
    opacity: 0;
  }
  .tab:hover .x,
  .tab.active .x {
    opacity: 0.7;
  }
  .x:hover {
    background: var(--hover);
    opacity: 1;
  }
  .new {
    border: 0;
    background: none;
    color: var(--muted);
    padding: 0 10px;
    white-space: nowrap;
    flex: none;
  }
  .new:hover {
    color: var(--fg);
    background: var(--hover);
  }
  .menu-anchor {
    display: flex;
  }
  .new {
    font-size: 15px;
  }
  .sessions {
    position: relative;
  }
  .menu {
    position: absolute;
    top: 30px;
    left: 8px;
    z-index: 10;
    min-width: 260px;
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
    background: var(--selected);
  }
  .menu .name {
    flex: none;
  }
  .menu .cmd {
    flex: 1;
    color: var(--muted);
    font: 11px Menlo, "SF Mono", Consolas, monospace;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .menu kbd {
    color: var(--muted);
    font: inherit;
    font-size: 11px;
  }
  .menu hr {
    border: 0;
    border-top: 1px solid var(--border);
    margin: 4px 0;
  }
  .panes {
    position: relative;
    flex: 1;
    min-height: 0;
  }
  .pane {
    position: absolute;
    inset: 0;
  }
  /* Keep hidden terminals laid out so they keep their size and state. */
  .pane.hidden {
    visibility: hidden;
    pointer-events: none;
  }
  .empty {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    align-items: center;
    justify-content: center;
    height: 100%;
  }
</style>

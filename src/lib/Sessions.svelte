<script lang="ts">
  import { ask } from "@tauri-apps/plugin-dialog";
  import { newlineFor } from "./agents";
  import type { Signal } from "./osc";
  import { sandboxOf, sessionLabel, type Session, type SessionStore, type Status } from "./session-store.svelte";
  import { sessionProfile, type Profile, type Settings } from "./settings.svelte";
  import { sandboxRemove } from "./ipc";
  import { isMacPlatform, matchShortcut, modLabel } from "./shortcuts";

  /** What a new tab of `p` runs, under the current sandbox and MCP settings. */
  const launchOpts = (p: Profile) =>
    sessionProfile(p, { requireSandbox: settings.requireSandbox, mcp: settings.mcpServer && settings.mcpRunning });

  /** The AWS a tab may use: its saved list, limited to what its profile still lists. */
  const tabAws = (s: Session) =>
    stillAllowedAws(
      s.profile.sandbox?.aws ?? null,
      s.profile.id ? (settings.profiles.find((p) => p.id === s.profile.id) ?? null) : undefined,
    );
  import AgentIcon from "./AgentIcon.svelte";
  import { accessLines, accessShort, sandboxAccess } from "./sandbox-access";
  import { stillAllowedAws } from "./aws-profiles";
  import Terminal from "./Terminal.svelte";
  import { appearance } from "./theme.svelte";

  let {
    store,
    settings,
    onsettings,
  }: {
    store: SessionStore;
    settings: Settings;
    /** Opens settings, optionally at a section. */
    onsettings: (section?: "sessions" | "shortcuts") => void;
  } = $props();

  const isMac = isMacPlatform();
  const mod = modLabel(isMac);

  let menuOpen = $state(false);
  let sessionsEl = $state<HTMLDivElement>();
  let newButton = $state<HTMLButtonElement>();
  let menuEl = $state<HTMLDivElement>();
  /** The + menu opens under the + button, moved left if it would run past the pane. */
  let menuLeft = $state(8);
  $effect(() => {
    if (!menuOpen || !sessionsEl || !newButton || !menuEl) return;
    const pane = sessionsEl.getBoundingClientRect();
    const at = newButton.getBoundingClientRect().left - pane.left;
    menuLeft = Math.max(8, Math.min(at, pane.width - menuEl.getBoundingClientRect().width - 8));
  });
  let editing = $state<number | null>(null);
  let draft = $state("");
  let tabs: HTMLDivElement;
  const terminals: Record<number, Terminal> = $state({});

  /** Types `text` into the current folder's active session; returns its label, or null. */
  export function send(text: string) {
    const s = store.active === null ? undefined : store.find(store.active);
    if (!s || !s.started || s.status === "exited") return null;
    return terminals[s.key]?.type(text) ? label(s) : null;
  }

  export function activeSession() {
    const s = store.active === null ? undefined : store.find(store.active);
    return s && s.started && s.status !== "exited" ? s : null;
  }

  export function add(profile: Profile) {
    store.add(launchOpts(profile), store.current);
    menuOpen = false;
  }

  async function close(s: Session) {
    const sandboxed = !!s.profile.sandbox && !s.profile.sandbox.error;
    if (s.started && s.status !== "exited" && (s.profile.command || sandboxed)) {
      const what = sandboxed ? "will be stopped and its sandbox removed" : "will be stopped";
      const ok = await ask(`Close "${label(s)}"? ${s.profile.name} ${what}.`, {
        title: "Close session",
        kind: "warning",
      });
      if (!ok) return;
    }
    store.remove(s.key);
    // One sandbox per tab: it goes with the tab (its conversation can't come back anyway).
    if (sandboxed) sandboxRemove(s.profile.sandbox!.provider, sandboxOf(s)).catch(() => {});
  }

  function signal(key: number, sig: Signal) {
    const now = performance.now();
    if (sig.kind === "progress") store.progress(key, sig.busy, now);
    else store.notify(key, sig.message, now);
  }

  const label = sessionLabel;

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

  // Drag a tab to reorder; a short move still counts as a click.
  let drag = $state<{ key: number; x: number; moved: boolean } | null>(null);

  function dragStart(e: PointerEvent, s: Session) {
    if (e.button !== 0 || (e.target as Element).closest("button, input")) return;
    drag = { key: s.key, x: e.clientX, moved: false };
    (e.currentTarget as Element).setPointerCapture(e.pointerId);
  }

  function dragMove(e: PointerEvent) {
    if (!drag) return;
    if (!drag.moved && Math.abs(e.clientX - drag.x) < 5) return;
    drag.moved = true;
    const rects = [...tabs.querySelectorAll<HTMLElement>(".tab")].map((el) => el.getBoundingClientRect());
    const key = drag.key;
    const others = rects.filter((_, i) => store.visible[i]?.key !== key);
    store.move(key, others.filter((r) => e.clientX > r.left + r.width / 2).length);
  }

  function dragEnd(e: PointerEvent) {
    if (!drag) return;
    (e.currentTarget as Element).releasePointerCapture(e.pointerId);
    if (!drag.moved) store.activate(drag.key);
    drag = null;
  }

  /** App-wide shortcuts (shortcuts.ts), also used so xterm lets them through. */
  export function isShortcut(e: KeyboardEvent) {
    return matchShortcut(e, isMac) !== null;
  }

  /** Handles the session shortcuts (new tab, tab by number, settings); false for others. */
  export function onKey(e: KeyboardEvent) {
    const id = matchShortcut(e, isMac);
    if (id === "newSession") {
      const first = settings.enabled[0];
      if (first) add(first);
      else menuOpen = true;
    } else if (id === "settings") {
      onsettings();
    } else if (id === "switchSession") {
      const s = store.visible[Number(e.code.slice(5)) - 1];
      if (s) store.activate(s.key);
    } else return false;
    e.preventDefault();
    return true;
  }

  const statusText: Record<Status, string> = {
    busy: "Working",
    idle: "Idle",
    attention: "Needs you",
    exited: "Exited",
  };

  const panes = $derived([...store.list].sort((a, b) => a.key - b.key));

  function tooltip(s: Session, i: number) {
    const status = !s.started
      ? "Not started (restored) — opens when selected"
      : `${statusText[s.status]}${s.message ? `: ${s.message}` : ""} · ${
          s.source === "agent" ? "status reported by the program" : "status guessed from output"
        }`;
    const key = i < 9 ? ` (${mod}${i + 1})` : "";
    const access = sandboxAccess(s, tabAws(s));
    const boxed = access ? ["", `Runs in Docker Sandbox ${sandboxOf(s)}`, ...accessLines(access)].join("\n") : "";
    return `${label(s)} — ${s.profile.command || "shell"}${key}${boxed}\n${status}\nDouble-click to rename, drag to reorder`;
  }
</script>

<svelte:window onclick={() => (menuOpen = false)} />

<div class="sessions" bind:this={sessionsEl}>
  <div class="tabs" role="tablist" bind:this={tabs}>
    {#each store.visible as s, i (s.key)}
      <div
        class="tab"
        class:active={s.key === store.active}
        class:dragging={drag?.key === s.key && drag.moved}
        class:sandboxed={!!s.profile.sandbox}
        role="tab"
        tabindex="0"
        aria-selected={s.key === store.active}
        title={tooltip(s, i)}
        onpointerdown={(e) => dragStart(e, s)}
        onpointermove={dragMove}
        onpointerup={dragEnd}
        onpointercancel={() => (drag = null)}
        ondblclick={() => startRename(s)}
        onkeydown={(e) => e.key === "Enter" && store.activate(s.key)}
        onauxclick={(e) => e.button === 1 && close(s)}
      >
        {#if i < 9}<span class="num" aria-hidden="true">{i + 1}</span>{/if}
        <span class="dot {s.started ? s.status : 'dormant'}"></span>
        {#if s.allowedHosts.length}<span class="extra-hosts">+{s.allowedHosts.length}</span>{/if}
        <AgentIcon profile={s.profile} />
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
        bind:this={newButton}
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

  <!-- The profile list: the + menu, and the empty pane's card. -->
  {#snippet profileList()}
    {#each settings.enabled as p, i (p.id)}
      <button role="menuitem" onclick={() => add(p)}>
        <AgentIcon profile={p} />
        <span class="name">{p.name}</span>
        <span class="cmd">{p.command || "shell"}</span>
        {#if i === 0}<kbd>{mod}T</kbd>{/if}
      </button>
    {:else}
      <p class="none">No session profiles are enabled yet.</p>
      <button role="menuitem" class="enable" onclick={() => ((menuOpen = false), onsettings("sessions"))}>
        Enable profiles…
      </button>
    {/each}
    <hr />
    <button role="menuitem" onclick={() => ((menuOpen = false), onsettings())}>
      <span class="spacer"></span><span class="name">Settings…</span>
      <kbd>{mod},</kbd>
    </button>
    <button role="menuitem" onclick={() => ((menuOpen = false), onsettings("shortcuts"))}>
      <span class="spacer"></span><span class="name">Keyboard shortcuts</span>
    </button>
  {/snippet}

  {#if menuOpen}
    <div bind:this={menuEl} class="menu" role="menu" aria-label="New session menu" style:left="{menuLeft}px">
      {@render profileList()}
    </div>
  {/if}

  <div class="panes">
    <!-- Every started session stays mounted (other folders' too) so it keeps
         running. Creation order, so reordering tabs never moves a terminal. -->
    {#each panes as s (s.key)}
      {#if s.started}
        {@const hidden = s.folder !== store.current || s.key !== store.active}
        <!-- Hidden panes stay laid out (their size and state kept) but off-screen,
             so xterm stops drawing them; inert keeps them out of Tab order and
             the accessibility tree. -->
        <div
          class="pane"
          class:hidden
          class:sandboxed={!!s.profile.sandbox}
          inert={hidden}
          aria-hidden={hidden ? "true" : undefined}
        >
          {#if s.profile.sandbox}
            {@const access = sandboxAccess(s, tabAws(s))}
            <span class="sandbox-label">{access ? accessShort(access) : "Docker Sandbox"}</span>
          {/if}
          <Terminal
            bind:this={terminals[s.key]}
            active={!hidden}
            theme={appearance.current.terminal}
            fontSize={settings.terminalFontSize}
            session={s.key}
            tabId={s.tabId}
            legacyConversation={s.legacyConversation}
            cwd={s.folder}
            command={(s.resume && s.profile.resume) || s.profile.command || null}
            plain={(s.resume && s.profile.resume ? s.profile.plain?.resume : s.profile.plain?.command) || null}
            sandbox={s.profile.sandbox
              ? {
                  provider: s.profile.sandbox.provider,
                  agent: s.profile.sandbox.agent,
                  args: s.resume ? s.profile.sandbox.resumeArgs : s.profile.sandbox.args,
                  allow: s.profile.sandbox.allow,
                  deny: s.profile.sandbox.deny,
                  inject: s.profile.sandbox.inject,
                  mcp: s.profile.sandbox.mcp,
                  aws: tabAws(s),
                  mounts: s.profile.sandbox.mounts,
                  fresh: s.resume ? s.profile.sandbox.args : undefined,
                  name: s.sandboxName,
                  error: s.profile.sandbox.error,
                }
              : null}
            newline={newlineFor(s.profile, settings.profiles.find((p) => p.id === s.profile.id)?.agent)}
            {isShortcut}
            onoutput={() => store.output(s.key, performance.now())}
            onsignal={(sig) => signal(s.key, sig)}
            ontitle={(t) => store.title(s.key, t)}
            onexit={() => store.exited(s.key)}
          />
        </div>
      {/if}
    {/each}
    {#if store.visible.length === 0}
      <div class="empty">
        <div class="menu card" role="menu" aria-label="New session">
          <p class="title">New session</p>
          {@render profileList()}
        </div>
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
    height: calc(30px * var(--ui-scale));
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
  .tab.dragging {
    opacity: 0.6;
    cursor: grabbing;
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
  /* A sandboxed tab: a green frame, matching its pane's green edge. */
  .tab.sandboxed {
    box-shadow: inset 0 0 0 1.5px var(--git-added);
    border-radius: 4px 4px 0 0;
  }
  /* Hosts its agent was allowed beyond the profile's (listed in the tooltip). */
  .extra-hosts {
    color: var(--git-added);
    font: calc(10px * var(--ui-scale)) var(--mono);
  }
  /* Position for the ⌘1–9 shortcut. */
  .num {
    min-width: 0.6em;
    margin-right: -2px;
    color: var(--muted);
    font-size: calc(11px * var(--ui-scale));
    opacity: 0.8;
  }
  .spacer {
    width: 14px;
    flex: none;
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
  .dot.dormant {
    border-style: dotted;
    opacity: 0.6;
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
    font-size: calc(15px * var(--ui-scale));
  }
  .sessions {
    position: relative;
  }
  .menu {
    position: absolute;
    top: calc(30px * var(--ui-scale));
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
    font: calc(11px * var(--ui-scale)) var(--mono);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .menu kbd {
    color: var(--muted);
    font: inherit;
    font-size: calc(11px * var(--ui-scale));
  }
  .menu .none {
    margin: 4px 8px 6px;
    color: var(--muted);
  }
  .menu .enable {
    color: var(--link);
  }
  /* The empty pane shows the + menu's list in place, as a card. */
  .menu.card {
    position: static;
    width: min(340px, 100% - 32px);
    box-shadow: 0 4px 16px rgba(0, 0, 0, 0.12);
  }
  .card .title {
    margin: 4px 8px 6px;
    color: var(--muted);
    font-size: calc(11px * var(--ui-scale));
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
    /* Hidden panes sit off to the left: no scrollbars for them. */
    overflow: hidden;
  }
  .pane {
    position: absolute;
    inset: 0;
  }
  /* Sandboxed tabs: a green edge and a label, so it's clear where the agent runs. */
  .pane.sandboxed {
    border-top: 2px solid var(--git-added);
  }
  .sandbox-label {
    max-width: 60%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    position: absolute;
    top: 4px;
    right: 14px;
    z-index: 1;
    padding: 1px 6px;
    color: var(--git-added);
    background: var(--term-bg);
    border: 1px solid currentColor;
    border-radius: 4px;
    font-size: calc(10px * var(--ui-scale));
    pointer-events: none;
    opacity: 0.85;
  }
  /* Keep hidden terminals laid out so they keep their size and state, but move
     them off-screen: xterm pauses rendering only when its IntersectionObserver
     says the terminal isn't visible, which visibility:hidden doesn't change.
     Output is still parsed (notifications, titles, acks); only drawing stops. */
  /* Hidden tabs: off-screen, so xterm stops drawing them, and out of layout
     (content-visibility), so their changing text costs nothing until shown.
     They keep their size, and keep parsing output (see output-gate.ts). */
  .pane.hidden {
    transform: translateX(-200vw);
    visibility: hidden;
    pointer-events: none;
    content-visibility: hidden;
  }
  .empty {
    display: grid;
    place-items: center;
    height: 100%;
  }
</style>

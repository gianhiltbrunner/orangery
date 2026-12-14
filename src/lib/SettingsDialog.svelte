<script lang="ts">
  import { onMount, untrack } from "svelte";
  import {
    FONT_SIZE,
    MCP_AGENTS,
    newId,
    sessionProfile,
    type Settings,
    type SettingsData,
    type UiFont,
  } from "./settings.svelte";
  import { THEMES, themeById } from "./themes";
  import AgentIcon from "./AgentIcon.svelte";
  import { appearance } from "./theme.svelte";

  let {
    settings,
    initial = "general",
    onclose,
  }: {
    settings: Settings;
    initial?: "general" | "sessions" | "appearance" | "shortcuts";
    onclose: () => void;
  } = $props();

  type Section = "general" | "sessions" | "appearance" | "shortcuts";
  const SECTIONS: { id: Section; label: string }[] = [
    { id: "general", label: "General" },
    { id: "sessions", label: "Sessions" },
    { id: "appearance", label: "Appearance" },
    { id: "shortcuts", label: "Shortcuts" },
  ];
  const FONTS: { id: UiFont; label: string }[] = [
    { id: "geist", label: "Geist" },
    { id: "system", label: "System" },
    { id: "mono", label: "JetBrains Mono" },
  ];
  const isMac = navigator.userAgent.includes("Mac");
  const mod = isMac ? "⌘" : "Ctrl+Shift+";

  const SCALES = [80, 90, 100, 110, 120, 130, 140, 150];

  // Every shortcut, for the Shortcuts section. App shortcuts use ⌘ on macOS
  // and Ctrl+Shift elsewhere, so the terminal keeps plain Ctrl keys.
  const SHORTCUTS: { group: string; keys: [string, string][] }[] = [
    {
      group: "Folders and windows",
      keys: [
        [`${mod}O`, "Open a folder"],
        [`${mod}B`, "Show or hide the file tree"],
        [`${mod}N`, "New file (in the shown file's folder)"],
        ...(isMac ? ([["⇧⌘N", "New window"]] as [string, string][]) : []),
      ],
    },
    {
      group: "Sessions",
      keys: [
        [`${mod}T`, "New session from the first profile"],
        [`${mod}1 – ${mod}9`, "Switch to session 1 to 9 (the number on its tab)"],
        [`${mod}L`, "Send the selected lines to the active session"],
        ["Double-click a tab", "Rename it"],
      ],
    },
    {
      group: "Preview and editor",
      keys: [
        [`${mod}E`, "Edit the shown file"],
        [isMac ? "⌘S" : "Ctrl+S", "Save"],
        [isMac ? "⌘Z / ⇧⌘Z" : "Ctrl+Z / Ctrl+Y", "Undo / redo"],
        [isMac ? "⌘F" : "Ctrl+F", "Find in the file while editing"],
        ["Esc", "Stop editing, or close the preview"],
      ],
    },
    {
      group: "Vim keys (when on, under Appearance)",
      keys: [
        ["i  or  e", "Edit the shown file"],
        ["j / k", "Scroll down / up"],
        ["gg / G", "Top / bottom"],
        ["Ctrl+d / Ctrl+u", "Half a page down / up"],
        [":w", "Save"],
        [":q  ·  :q!", "Close the file  ·  without saving"],
        [":wq  ·  :x  ·  ZZ", "Save and close"],
      ],
    },
    { group: "App", keys: [[`${mod},`, "Settings"]] },
  ];

  /** Profiles whose full commands (with what Pitwall adds) are shown. */
  let expanded = $state<Record<string, boolean>>({});

  // Edit a copy taken on open; nothing is saved until Save.
  let draft = $state<SettingsData>(untrack(() => settings.snapshot()));
  let section = $state<Section>(untrack(() => initial));
  let error = $state<string | null>(null);
  let saving = $state(false);
  let dialog: HTMLDialogElement;

  const invalid = $derived(draft.profiles.some((p) => !p.name.trim()));

  // Preview theme and font live; Cancel restores the saved ones.
  $effect(() => appearance.set(draft.theme));
  $effect(() => appearance.setFont(draft.uiFont));
  $effect(() => appearance.setScale(draft.uiScale));

  function cancel() {
    appearance.set(settings.theme);
    appearance.setFont(settings.uiFont);
    appearance.setScale(settings.uiScale);
    onclose();
  }

  function addProfile() {
    draft.profiles.push({ id: newId(), name: "", command: "", resume: "", enabled: true, mcp: false });
  }

  function removeProfile(i: number) {
    const [p] = draft.profiles.splice(i, 1);
    if (draft.startup === p.id) draft.startup = null;
  }

  function move(i: number, dir: number) {
    const j = i + dir;
    if (j < 0 || j >= draft.profiles.length) return;
    [draft.profiles[i], draft.profiles[j]] = [draft.profiles[j], draft.profiles[i]];
  }

  // A disabled profile can't open on start.
  $effect(() => {
    if (draft.startup && !draft.profiles.some((p) => p.id === draft.startup && p.enabled)) draft.startup = null;
  });

  async function save() {
    saving = true;
    try {
      await settings.save({
        ...draft,
        profiles: draft.profiles.map((p) => ({
          ...p,
          name: p.name.trim(),
          command: p.command.trim(),
          resume: p.resume.trim(),
        })),
      });
      onclose();
    } catch (e) {
      error = String(e);
    } finally {
      saving = false;
    }
  }

  onMount(() => dialog.showModal());
</script>

<dialog bind:this={dialog} oncancel={(e) => (e.preventDefault(), cancel())} aria-label="Settings">
  <form method="dialog" onsubmit={(e) => (e.preventDefault(), save())}>
    <nav>
      <h2>Settings</h2>
      {#each SECTIONS as s (s.id)}
        <button type="button" class:on={section === s.id} onclick={() => (section = s.id)}>{s.label}</button>
      {/each}
    </nav>

    <div class="body">
      <div class="content">
        {#if section === "general"}
          <h3>General</h3>
          <label class="row">
            <span>Open on start</span>
            <select bind:value={draft.startup}>
              <option value={null}>Nothing</option>
              {#each draft.profiles.filter((p) => p.enabled) as p (p.id)}
                <option value={p.id}>{p.name || "(unnamed)"}</option>
              {/each}
            </select>
          </label>
          <label class="row check">
            <input type="checkbox" bind:checked={draft.reopenLastFolder} />
            <span>Reopen the last folder on launch</span>
          </label>

          <h3 class="sub">Notifications</h3>
          <label class="row check">
            <input type="checkbox" bind:checked={draft.notifications} />
            <span>Notify me when a session I can't see needs me</span>
          </label>
          <p class="help">
            Pitwall understands the signals agents send: terminal notifications (OSC 9, 777 and 99),
            the bell, and progress reports (OSC 9;4). For programs that send none, a long burst of
            output followed by silence counts too. In Claude Code, set <code>/config</code> →
            Notifications to “iTerm2” or “Terminal bell” so its questions reach you.
          </p>
        {:else if section === "sessions"}
          <h3>Session profiles</h3>
          <p class="help">
            Each profile opens a terminal tab and types its command into your login shell, so your
            PATH applies and you land back in the shell when it exits. Leave the command empty for a
            plain shell. Tick <em>On</em> to show a profile in the + menu; the first enabled one
            opens with {mod}T. Double-click a tab to rename it.
          </p>
          <p class="help">
            Tabs come back after a restart. The <em>resume</em> command runs instead of the command
            for the first restored tab of that profile in each folder (e.g.
            <code>codex resume --last</code>); empty means the command. Claude tabs each reopen their
            own conversation: Pitwall gives every tab an id and adds it to <code>claude</code> and
            <code>claude --resume</code>. Custom profiles can use the id as
            <code>$PITWALL_TAB_ID</code>; a resume command using it runs for every tab.
          </p>
          <div class="grid">
            <span class="head" title="Shown in the + menu">On</span>
            <span></span>
            <span class="head">Name</span>
            <span class="head">Command</span>
            <span class="head">Resume with</span>
            <span class="head" title="Connect to Pitwall's MCP server (known agents)">MCP</span>
            <span></span>
            {#each draft.profiles as p, i (p.id)}
              <input type="checkbox" bind:checked={p.enabled} aria-label="Enable {p.name || 'profile'}" />
              <AgentIcon profile={p} size={16} />
              <input bind:value={p.name} placeholder="e.g. Codex" aria-label="Profile name" />
              <input
                class="mono"
                bind:value={p.command}
                placeholder="(plain shell)"
                aria-label="Command"
                spellcheck="false"
                autocapitalize="off"
                autocomplete="off"
              />
              <input
                class="mono"
                bind:value={p.resume}
                placeholder="(same as command)"
                aria-label="Resume command"
                spellcheck="false"
                autocapitalize="off"
                autocomplete="off"
              />
              {#if MCP_AGENTS.includes(p.id)}
                <input
                  type="checkbox"
                  class="mcp"
                  bind:checked={p.mcp}
                  aria-label="Connect {p.name || 'profile'} to Pitwall's MCP server"
                  title="Lets {p.name || 'the agent'} read your preview selection and show you files"
                />
              {:else}
                <span></span>
              {/if}
              <span class="actions">
                <button
                  type="button"
                  class="expand"
                  class:open={expanded[p.id]}
                  title="Show what a new tab runs"
                  aria-expanded={!!expanded[p.id]}
                  aria-controls="runs-{p.id}"
                  onclick={() => (expanded[p.id] = !expanded[p.id])}>›</button
                >
                <button type="button" title="Move up" disabled={i === 0} onclick={() => move(i, -1)}>↑</button>
                <button
                  type="button"
                  title="Move down"
                  disabled={i === draft.profiles.length - 1}
                  onclick={() => move(i, 1)}>↓</button
                >
                <button type="button" title="Remove" onclick={() => removeProfile(i)}>×</button>
              </span>
              {#if expanded[p.id]}
                {@const run = sessionProfile(p)}
                <dl class="runs" id="runs-{p.id}" aria-label="What a new {p.name || 'profile'} tab runs">
                  <dt>Runs</dt>
                  <dd><code>{run.command || "(plain shell)"}</code></dd>
                  <dt>Resumes with</dt>
                  <dd><code>{run.resume || run.command || "(plain shell)"}</code></dd>
                </dl>
              {/if}
            {/each}
          </div>
          <button type="button" class="add" onclick={addProfile}>+ Add profile</button>
          <p class="help note">
            <strong>›</strong> shows the full command a new tab runs, with what Pitwall adds:
            <code>$PITWALL_TAB_ID</code> is the tab's own id, the other <code>$PITWALL_…</code> variables
            connect to the MCP server.
          </p>
          <p class="help note">
            <strong>MCP</strong> lets an agent read what you selected in the preview and show you files.
            Pitwall runs the server itself, on 127.0.0.1 with a separate token per tab. For other
            agents, point their MCP settings at <code>$PITWALL_MCP_URL</code> (Streamable HTTP, header
            <code>Authorization: Bearer $PITWALL_MCP_TOKEN</code>), or pass the ready-made config file
            <code>$PITWALL_MCP_CONFIG</code>. Every session has these variables.
          </p>
        {:else if section === "shortcuts"}
          <h3>Shortcuts</h3>
          {#each SHORTCUTS as g (g.group)}
            <h4>{g.group}</h4>
            <dl class="keys">
              {#each g.keys as [keys, what] (keys)}
                <dt><kbd>{keys}</kbd></dt>
                <dd>{what}</dd>
              {/each}
            </dl>
          {/each}
        {:else}
          <h3>Appearance</h3>
          <div class="row top">
            <span>Theme</span>
            <div class="themes" role="radiogroup" aria-label="Theme">
              <button
                type="button"
                role="radio"
                aria-checked={draft.theme === "system"}
                class:on={draft.theme === "system"}
                onclick={() => (draft.theme = "system")}
              >
                <span class="swatch system">
                  <span style:background={themeById("light")!.vars.bg}></span><span style:background={themeById("dark")!.vars.bg}></span>
                </span>
                System
              </button>
              {#each THEMES as t (t.id)}
                <button
                  type="button"
                  role="radio"
                  aria-checked={draft.theme === t.id}
                  class:on={draft.theme === t.id}
                  onclick={() => (draft.theme = t.id)}
                >
                  <span class="swatch" style:background={t.vars.bg} style:border-color={t.vars.border}>
                    <span style:background={t.vars.panel}></span>
                    <i style:background={t.vars.fg}></i><i style:background={t.vars.link}></i>
                  </span>
                  {t.label}
                </button>
              {/each}
            </div>
          </div>
          <div class="row">
            <span>Interface font</span>
            <div class="segmented" role="radiogroup" aria-label="Interface font">
              {#each FONTS as f (f.id)}
                <button
                  type="button"
                  role="radio"
                  aria-checked={draft.uiFont === f.id}
                  class:on={draft.uiFont === f.id}
                  onclick={() => (draft.uiFont = f.id)}>{f.label}</button
                >
              {/each}
            </div>
          </div>
          <label class="row check">
            <span>Vim keys</span>
            <input type="checkbox" bind:checked={draft.editorVim} />
            <span class="muted">
              In the editor (<code>:w</code> saves, <code>:q</code> closes the file) and the preview (<code>i</code> edits,
              <code>j</code>/<code>k</code>, <code>gg</code>/<code>G</code>)
            </span>
          </label>
          <label class="row">
            <span>Interface text size</span>
            <select bind:value={draft.uiScale}>
              {#each SCALES as s (s)}<option value={s}>{s}%</option>{/each}
            </select>
          </label>
          <label class="row">
            <span>Terminal font size</span>
            <input
              type="number"
              class="num"
              min={FONT_SIZE.min}
              max={FONT_SIZE.max}
              bind:value={draft.terminalFontSize}
            />
            <span class="muted">px</span>
          </label>
        {/if}
      </div>

      {#if error}<p class="error">{error}</p>{/if}

      <footer>
        <button type="button" onclick={cancel}>Cancel</button>
        <button type="submit" class="primary" disabled={invalid || saving}>Save</button>
      </footer>
    </div>
  </form>
</dialog>

<style>
  dialog {
    width: min(860px, calc(100vw - 32px));
    height: min(520px, calc(100vh - 48px));
    padding: 0;
    border: 1px solid var(--border);
    border-radius: 10px;
    background: var(--bg);
    color: var(--fg);
    box-shadow: 0 16px 48px rgba(0, 0, 0, 0.35);
    overflow: hidden;
  }
  dialog::backdrop {
    background: rgba(0, 0, 0, 0.35);
  }
  form {
    display: flex;
    height: 100%;
  }
  nav {
    flex: none;
    width: 170px;
    padding: 16px 8px;
    background: var(--panel);
    border-right: 1px solid var(--border);
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  nav h2 {
    margin: 0 8px 12px;
    font-size: calc(14px * var(--ui-scale));
  }
  nav button {
    text-align: left;
    padding: 6px 10px;
    border: 0;
    border-radius: 5px;
    background: none;
    color: inherit;
  }
  nav button:hover {
    background: var(--hover);
  }
  nav button.on {
    background: var(--selected);
  }
  .body {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-width: 0;
  }
  .content {
    flex: 1;
    overflow: auto;
    padding: 16px 20px;
  }
  h3 {
    margin: 0 0 14px;
    font-size: calc(15px * var(--ui-scale));
  }
  h4 {
    margin: 16px 0 6px;
    color: var(--muted);
    font-size: calc(12px * var(--ui-scale));
    font-weight: 500;
  }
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
  h3.sub {
    margin-top: 22px;
  }
  code {
    font: 0.92em var(--mono);
  }
  .help {
    margin: 0 0 14px;
    color: var(--muted);
    line-height: 1.45;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 10px;
    margin-bottom: 14px;
  }
  .row > span:first-child {
    width: 140px;
    flex: none;
  }
  .row.top {
    align-items: flex-start;
  }
  .themes {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(112px, 1fr));
    gap: 8px;
    flex: 1;
  }
  .themes button {
    display: flex;
    flex-direction: column;
    gap: 5px;
    padding: 5px 5px 6px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: none;
    color: inherit;
    text-align: left;
  }
  .themes button:hover {
    background: var(--hover);
  }
  .themes button.on {
    border-color: var(--link);
    box-shadow: 0 0 0 1px var(--link);
  }
  .swatch {
    position: relative;
    display: flex;
    align-items: flex-end;
    gap: 4px;
    height: 34px;
    padding: 0 0 6px 34%;
    border: 1px solid;
    border-radius: 4px;
    overflow: hidden;
    box-sizing: border-box;
  }
  .swatch > span {
    position: absolute;
    inset: 0 auto 0 0;
    width: 28%;
  }
  .swatch i {
    width: 28%;
    height: 4px;
    border-radius: 2px;
  }
  .swatch.system {
    padding: 0;
    border-color: var(--border);
  }
  .swatch.system > span {
    position: static;
    flex: 1;
    width: auto;
    height: 100%;
  }
  .row.check > span {
    width: auto;
  }
  .grid {
    display: grid;
    grid-template-columns: auto auto 110px 1fr 1fr auto auto;
    gap: 6px 8px;
    align-items: center;
  }
  .mcp {
    justify-self: center;
  }
  .note {
    margin-top: 16px;
    font-size: calc(12px * var(--ui-scale));
  }
  .head {
    color: var(--muted);
    font-size: calc(12px * var(--ui-scale));
  }
  input:not([type="checkbox"]),
  select {
    font: inherit;
    color: inherit;
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 4px;
    padding: 4px 6px;
    min-width: 0;
  }
  .mono {
    font-family: var(--mono);
    font-size: calc(12px * var(--ui-scale));
  }
  .num {
    width: 64px;
  }
  .muted {
    color: var(--muted);
  }
  .actions {
    display: flex;
    gap: 2px;
  }
  button {
    color: inherit;
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 4px;
    padding: 3px 10px;
  }
  button:disabled {
    opacity: 0.4;
  }
  .actions button {
    width: 26px;
    padding: 3px 0;
  }
  .expand {
    transition: transform 0.1s;
  }
  .expand.open {
    transform: rotate(90deg);
  }
  .runs {
    grid-column: 3 / -1;
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 4px 10px;
    margin: 0 0 6px;
    padding: 8px 10px;
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 6px;
  }
  .runs dt {
    color: var(--muted);
    font-size: calc(12px * var(--ui-scale));
  }
  .runs dd {
    margin: 0;
    min-width: 0;
  }
  .runs code {
    white-space: pre-wrap;
    word-break: break-all;
    user-select: text;
  }
  .add {
    margin-top: 8px;
  }
  .segmented {
    display: flex;
  }
  .segmented button {
    border-radius: 0;
    margin-left: -1px;
  }
  .segmented button:first-child {
    border-radius: 4px 0 0 4px;
    margin-left: 0;
  }
  .segmented button:last-child {
    border-radius: 0 4px 4px 0;
  }
  .segmented button.on {
    background: var(--selected);
  }
  .error {
    margin: 0 20px;
    color: #f85149;
  }
  footer {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    padding: 12px 20px;
    border-top: 1px solid var(--border);
  }
  .primary {
    background: var(--link);
    border-color: var(--link);
    color: white;
  }
</style>

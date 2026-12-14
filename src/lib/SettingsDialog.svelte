<script lang="ts">
  import { onMount, untrack } from "svelte";
  import {
    FONT_SIZE,
    isAgent,
    MCP_AGENTS,
    newId,
    sessionProfile,
    validAwsRegion,
    validHost,
    type Settings,
    type SettingsData,
    type UiFont,
  } from "./settings.svelte";
  import { THEMES, themeById } from "./themes";
  import { awsProfiles, sandboxPolicy, sandboxPolicyRemove, sandboxPolicySet, sandboxStatus } from "./ipc";
  import { explainSbx, needsSignIn } from "./sbx-errors";
  import AgentIcon from "./AgentIcon.svelte";
  import { appearance } from "./theme.svelte";

  let {
    settings,
    initial = "general",
    onclose,
  }: {
    settings: Settings;
    initial?: "general" | "sessions" | "sandbox" | "appearance" | "shortcuts";
    onclose: () => void;
  } = $props();

  type Section = "general" | "sessions" | "sandbox" | "appearance" | "shortcuts";
  const SECTIONS: { id: Section; label: string }[] = [
    { id: "general", label: "General" },
    { id: "sessions", label: "Sessions" },
    { id: "sandbox", label: "Sandbox" },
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



  // Edit a copy taken on open; nothing is saved until Save.
  let draft = $state<SettingsData>(untrack(() => settings.snapshot()));
  let section = $state<Section>(untrack(() => initial));

  /** The profile whose page is shown under Sessions. */
  let selectedId = $state<string | null>(null);
  const current = $derived(draft.profiles.find((p) => p.id === selectedId) ?? draft.profiles[0]);
  let hostError = $state<string | null>(null);
  /** The host's AWS profiles; null when there are none (no CLI). */
  let awsList = $state<string[] | null | undefined>(undefined);
  $effect(() => {
    if (section !== "sessions" || awsList !== undefined) return;
    awsProfiles().then(
      (l) => (awsList = l.length ? l : null),
      () => (awsList = null),
    );
  });

  // Sandbox: what's installed, and sbx's global network rules.
  let sbx = $state<{ sbx: string | null; sbxVersion: string | null } | undefined>(undefined);
  let policy = $state<string | null>(null);
  let policyHost = $state("");
  let policyBusy = $state(false);
  let policyMessage = $state<string | null>(null);
  /** sbx answered "not signed in to Docker". */
  let signedOut = $state(false);

  $effect(() => {
    if (section !== "sandbox" && section !== "sessions") return;
    if (sbx === undefined) {
      sandboxStatus().then(
        (s) => {
          sbx = s;
          if (s.sbx) loadPolicy();
        },
        () => (sbx = { sbx: null, sbxVersion: null }),
      );
    }
  });

  function loadPolicy() {
    sandboxPolicy().then(
      (p) => (policy = p || "(no rules)"),
      (e) => {
        signedOut = needsSignIn(e);
        policy = signedOut ? null : `Couldn't read the rules: ${explainSbx(e)}`;
      },
    );
  }

  /** Allow, block or drop a global host rule through `sbx policy`. */
  async function changePolicy(action: "allow" | "deny" | "remove") {
    const host = policyHost.trim();
    if (!validHost(host)) return void (policyMessage = `Not a host name or address: ${host || "(empty)"}`);
    policyBusy = true;
    try {
      const out = action === "remove" ? await sandboxPolicyRemove(host) : await sandboxPolicySet(action === "allow", host);
      policyMessage = out || "Done.";
      policyHost = "";
      loadPolicy();
    } catch (e) {
      signedOut = needsSignIn(e);
      policyMessage = explainSbx(e);
    } finally {
      policyBusy = false;
    }
  }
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
    selectedId = null;
    queueMicrotask(() => (selectedId = draft.profiles.at(-1)?.id ?? null));
    draft.profiles.push({ id: newId(), name: "", command: "", resume: "", enabled: true, mcp: false, sandbox: "host", sandboxAllow: [], sandboxDeny: [], awsProfile: "", awsRegion: "" });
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
            Each profile opens a terminal tab: by default its command is typed into your login shell,
            so your PATH applies. Leave the command empty for a plain shell. Tick a profile to show it
            in the + menu; the first one opens with {mod}T.
          </p>
          <div class="profiles">
            <ul class="plist" aria-label="Profiles">
              {#each draft.profiles as p, i (p.id)}
                <li class:on={p.id === current?.id}>
                  <input type="checkbox" bind:checked={p.enabled} aria-label="Enable {p.name || 'profile'}" />
                  <button type="button" class="pick" onclick={() => (selectedId = p.id)} aria-current={p.id === current?.id}>
                    <AgentIcon profile={p} size={16} />
                    <span class="pname">{p.name || "(unnamed)"}</span>
                    {#if p.sandbox === "sbx" || (draft.requireSandbox && isAgent(p))}
                      <span class="boxed" title="Runs in a Docker Sandbox">sandbox</span>
                    {/if}
                  </button>
                  <span class="actions">
                    <button type="button" title="Move up" disabled={i === 0} onclick={() => move(i, -1)}>↑</button>
                    <button
                      type="button"
                      title="Move down"
                      disabled={i === draft.profiles.length - 1}
                      onclick={() => move(i, 1)}>↓</button
                    >
                    <button type="button" title="Remove" onclick={() => removeProfile(i)}>×</button>
                  </span>
                </li>
              {/each}
              <li><button type="button" class="add" onclick={addProfile}>+ Add profile</button></li>
            </ul>
            {#if current}
              {@const p = current}
              {@const forced = draft.requireSandbox && isAgent(p)}
              {@const boxed = p.sandbox === "sbx" || forced}
              {@const run = sessionProfile(p, { requireSandbox: draft.requireSandbox, mcp: draft.mcpServer })}
              <section class="detail" aria-label="{p.name || 'Profile'} settings">
                <label class="field">
                  <span>Name</span>
                  <input bind:value={p.name} placeholder="e.g. Codex" aria-label="Profile name" />
                </label>
                <label class="field">
                  <span>Command</span>
                  <input
                    class="mono"
                    bind:value={p.command}
                    placeholder="(plain shell)"
                    aria-label="Command"
                    spellcheck="false"
                    autocapitalize="off"
                    autocomplete="off"
                  />
                </label>
                <label class="field">
                  <span>Resume with</span>
                  <input
                    class="mono"
                    bind:value={p.resume}
                    placeholder="(same as command)"
                    aria-label="Resume command"
                    spellcheck="false"
                    autocapitalize="off"
                    autocomplete="off"
                  />
                </label>
                <p class="help small">
                  Runs instead of the command when a tab comes back after a restart (e.g.
                  <code>codex resume --last</code>). Claude tabs each reopen their own conversation.
                </p>

                <div class="field">
                  <span>Runs in</span>
                  <div class="segmented" role="radiogroup" aria-label="Runs in">
                    <button
                      type="button"
                      role="radio"
                      aria-checked={!boxed}
                      class:on={!boxed}
                      disabled={forced}
                      title={forced ? "Agents must run in a sandbox (Settings > Sandbox)" : ""}
                      onclick={() => (p.sandbox = "host")}>This computer</button
                    >
                    <button
                      type="button"
                      role="radio"
                      aria-checked={boxed}
                      class:on={boxed}
                      onclick={() => (p.sandbox = "sbx")}>Docker Sandbox</button
                    >
                  </div>
                </div>
                {#if boxed}
                  <p class="help small">
                    A microVM that sees only the session's folder (<a href="#sandbox" onclick={(e) => (e.preventDefault(), (section = "sandbox"))}>sbx</a>,
                    installed separately).
                    {#if draft.mcpServer}
                      Pitwall comes along: <code>$EDITOR</code> and a <code>pitwall</code> command (open,
                      edit, selection, status), from a read-only folder, plus an allow rule for Pitwall's
                      port on this sandbox only.
                    {:else}
                      Pitwall's MCP server is off, so nothing of Pitwall goes into the sandbox.
                    {/if}
                    {#if forced}Required: agents must run in a sandbox.{/if}
                  </p>
                  {#each [{ key: "sandboxAllow", label: "Also allowed hosts", hint: "e.g. registry.npmjs.org, 192.168.1.10:1234" }, { key: "sandboxDeny", label: "Blocked hosts", hint: "e.g. *.example.com" }] as list (list.key)}
                    {@const hosts = p[list.key as "sandboxAllow" | "sandboxDeny"]}
                    <div class="field top">
                      <span>{list.label}</span>
                      <div class="hosts">
                        {#each hosts as h, j (h)}
                          <span class="chip">
                            <code>{h}</code>
                            <button type="button" title="Remove {h}" onclick={() => hosts.splice(j, 1)}>×</button>
                          </span>
                        {/each}
                        <input
                          class="mono"
                          placeholder={list.hint}
                          aria-label={list.label}
                          spellcheck="false"
                          autocapitalize="off"
                          autocomplete="off"
                          onkeydown={(e) => {
                            if (e.key !== "Enter") return;
                            e.preventDefault();
                            const input = e.currentTarget;
                            const host = input.value.trim();
                            if (!validHost(host)) return void (hostError = `Not a host name or address: ${host}`);
                            if (!hosts.includes(host)) hosts.push(host);
                            input.value = "";
                            hostError = null;
                          }}
                        />
                      </div>
                    </div>
                  {/each}
                  {#if hostError}<p class="error small">{hostError}</p>{/if}
                  <div class="field">
                    <span>AWS</span>
                    <div class="aws">
                      <select bind:value={p.awsProfile} aria-label="AWS profile" disabled={!draft.mcpServer}>
                        <option value="">Off</option>
                        {#each awsList ?? [] as name (name)}<option value={name}>{name}</option>{/each}
                        {#if p.awsProfile && !(awsList ?? []).includes(p.awsProfile)}
                          <option value={p.awsProfile}>{p.awsProfile}</option>
                        {/if}
                      </select>
                      {#if p.awsProfile}
                        <input
                          class="mono region"
                          bind:value={p.awsRegion}
                          placeholder="eu-central-1"
                          aria-label="AWS region"
                          spellcheck="false"
                          autocapitalize="off"
                          autocomplete="off"
                        />
                      {/if}
                    </div>
                  </div>
                  <p class="help small">
                    {#if !draft.mcpServer}
                      AWS goes through Pitwall's server, which is off.
                    {:else if awsList === null}
                      No AWS profiles found (the aws CLI isn't installed or has none).
                    {:else}
                      Requests are signed on this computer with this profile's credentials (SSO and roles
                      work); the sandbox only gets a placeholder key. Use a dedicated, minimal role.
                      {#if p.awsProfile && !validAwsRegion(p.awsRegion)}<span class="error">Set a region.</span>{/if}
                    {/if}
                  </p>
                  <p class="help small">
                    For this agent's sandboxes, on top of the global rules under Sandbox. Press Enter to add.
                  </p>
                {/if}
                {#if boxed ? MCP_AGENTS.includes(p.id) && p.id !== "pi" : MCP_AGENTS.includes(p.id)}
                  <label class="field check">
                    <span>MCP</span>
                    <input
                      type="checkbox"
                      bind:checked={p.mcp}
                      disabled={!draft.mcpServer}
                      aria-label="Connect {p.name || 'profile'} to Pitwall's MCP server"
                    />
                    <span class="muted">
                      {draft.mcpServer
                        ? "Lets it read your preview selection and show you files"
                        : "Pitwall's MCP server is off (Settings > Sandbox)"}
                    </span>
                  </label>
                {/if}

                <dl class="runs" aria-label="What a new {p.name || 'profile'} tab runs">
                  {#if run.sandbox?.error}
                    <dt>Can't run</dt>
                    <dd class="error">{run.sandbox.error}</dd>
                  {:else if run.sandbox}
                    {@const extra = run.sandbox.mcp ? ["<Pitwall's MCP config>"] : []}
                    {#if run.sandbox.aws}
                      <dt>AWS</dt>
                      <dd>signed on this computer as <code>{run.sandbox.aws.profile}</code> ({run.sandbox.aws.region})</dd>
                    {/if}
                    {@const argv = (args: string[]) =>
                      [
                        "sbx run --name pitwall-<tab id>",
                        run.sandbox!.agent,
                        "<folder>",
                        ...(run.sandbox!.inject ? ["<Pitwall's files>:ro"] : []),
                        ...(extra.length || args.length ? ["--", ...extra, ...args] : []),
                      ].join(" ")}
                    <dt>Runs</dt>
                    <dd><code>{argv(run.sandbox.args)}</code></dd>
                    <dt>Resumes with</dt>
                    <dd><code>{argv(run.sandbox.resumeArgs)}</code></dd>
                  {:else}
                    <dt>Runs</dt>
                    <dd><code>{run.command || "(plain shell)"}</code></dd>
                    <dt>Resumes with</dt>
                    <dd><code>{run.resume || run.command || "(plain shell)"}</code></dd>
                  {/if}
                </dl>
              </section>
            {/if}
          </div>
          <p class="help mcpnote">
            <strong>MCP</strong> lets an agent read what you selected in the preview and show you files.
            Pitwall runs the server itself, on 127.0.0.1 with a separate token per tab. For other
            agents on this computer, point their MCP settings at <code>$PITWALL_MCP_URL</code>
            (Streamable HTTP, header <code>Authorization: Bearer $PITWALL_MCP_TOKEN</code>), or pass
            the ready-made config file <code>$PITWALL_MCP_CONFIG</code>. Every session has these
            variables.
          </p>
        {:else if section === "sandbox"}
          <h3>Sandbox</h3>
          <p class="help">
            Agents can run in a Docker Sandbox: a microVM per tab that sees only the session's folder,
            with network access set by rules. Pitwall doesn't ship it: install <code>sbx</code> from
            Docker and sign in once with <code>sbx login</code>. Docker Desktop isn't needed.
          </p>
          <div class="row">
            <span>Docker Sandboxes</span>
            {#if sbx === undefined}
              <span class="muted">Checking…</span>
            {:else if sbx.sbx}
              <span>
                Installed{sbx.sbxVersion ? `: ${sbx.sbxVersion}` : ""}{signedOut ? " · not signed in" : ""}
                <span class="muted">({sbx.sbx})</span>
              </span>
            {:else}
              <span class="muted">
                Not installed. macOS: <code>brew trust docker/tap &amp;&amp; brew install docker/tap/sbx</code> ·
                Windows: <code>winget install -h Docker.sbx</code> · Ubuntu: <code>sudo apt install docker-sbx</code>
              </span>
            {/if}
          </div>
          {#if signedOut}
            <p class="warning" role="alert">
              <strong>Not signed in to Docker.</strong> Sandboxes can't start until you run
              <code>sbx login</code> once in a terminal tab on this computer account (it opens Docker's
              sign-in in your browser). Then reopen Settings.
            </p>
          {/if}
          <label class="row check">
            <span>Agents must run in a sandbox</span>
            <input type="checkbox" bind:checked={draft.requireSandbox} />
            <span class="muted">Claude, Codex, opencode and other agents never start on this computer; plain shells still do</span>
          </label>
          <label class="row check">
            <span>Pitwall's MCP server</span>
            <input type="checkbox" bind:checked={draft.mcpServer} />
            <span class="muted">
              Lets agents read your selection and show you files (127.0.0.1, a token per tab), and brings
              <code>$EDITOR</code> and the <code>pitwall</code> command into sandboxes. Off: none of it, here
              or in any sandbox (for policies that allow local MCP servers only in a sandbox). Applies
              after a restart{settings.mcpRunning !== draft.mcpServer ? " (pending)" : ""}.
            </span>
          </label>

          <h3 class="sub">Network rules for all sandboxes</h3>
          <p class="help">
            sbx's own policy (<code>sbx policy</code>), shared by every sandbox and applied right away,
            outside Save. Agents can add their own on their profile page.
          </p>
          {#if sbx?.sbx}
            {#if !signedOut}
              <pre class="policy" aria-label="Current network rules">{policy ?? "Loading…"}</pre>
            {/if}
            <div class="row">
              <input
                class="mono"
                bind:value={policyHost}
                placeholder="host, e.g. 192.168.1.10 or *.npmjs.org"
                aria-label="Host for a network rule"
                spellcheck="false"
                autocapitalize="off"
                autocomplete="off"
              />
              <button type="button" disabled={policyBusy} onclick={() => changePolicy("allow")}>Allow</button>
              <button type="button" disabled={policyBusy} onclick={() => changePolicy("deny")}>Block</button>
              <button type="button" disabled={policyBusy} onclick={() => changePolicy("remove")}>Remove rule</button>
            </div>
            {#if policyMessage}<p class="help small">{policyMessage}</p>{/if}
          {:else}
            <p class="help">Install sbx to see and change its rules.</p>
          {/if}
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
  .mcpnote {
    margin-top: 16px;
    font-size: calc(12px * var(--ui-scale));
  }
  .profiles {
    display: grid;
    grid-template-columns: 220px 1fr;
    gap: 14px;
    align-items: start;
  }
  .plist {
    margin: 0;
    padding: 4px;
    list-style: none;
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 6px;
  }
  .plist li {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 2px 4px;
    border-radius: 4px;
  }
  .plist li.on {
    background: var(--selected);
  }
  .plist .pick {
    display: flex;
    align-items: center;
    gap: 6px;
    flex: 1;
    min-width: 0;
    padding: 4px 2px;
    border: 0;
    background: none;
    text-align: left;
  }
  .plist .pname {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .plist .actions {
    opacity: 0.6;
  }
  .plist li:hover .actions,
  .plist li.on .actions {
    opacity: 1;
  }
  .plist .actions button {
    width: 20px;
    padding: 1px 0;
    background: none;
    border: 0;
  }
  .plist .add {
    margin: 4px 0 0;
    border: 0;
    background: none;
    color: var(--link);
  }
  .boxed {
    padding: 0 4px;
    color: var(--git-added);
    border: 1px solid currentColor;
    border-radius: 3px;
    font: calc(10px * var(--ui-scale)) var(--mono);
  }
  .detail {
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-width: 0;
  }
  .field {
    display: grid;
    grid-template-columns: 110px 1fr;
    gap: 8px;
    align-items: center;
  }
  .field.top {
    align-items: start;
  }
  .field.check {
    grid-template-columns: 110px auto 1fr;
  }
  .field > span:first-child {
    color: var(--muted);
  }
  .aws {
    display: flex;
    gap: 6px;
  }
  .aws .region {
    width: 130px;
  }
  .hosts {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    align-items: center;
  }
  .hosts input {
    flex: 1;
    min-width: 160px;
  }
  .chip {
    display: inline-flex;
    align-items: center;
    gap: 2px;
    padding: 1px 2px 1px 6px;
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 10px;
  }
  .chip button {
    padding: 0 4px;
    border: 0;
    background: none;
  }
  .small {
    margin: -2px 0 2px 118px;
    font-size: calc(12px * var(--ui-scale));
  }
  .error {
    color: var(--git-deleted);
  }
  .warning {
    margin: 0 0 14px;
    padding: 8px 10px;
    color: var(--fg);
    background: var(--panel);
    border: 1px solid var(--git-modified);
    border-left-width: 3px;
    border-radius: 6px;
  }
  .policy {
    max-height: 160px;
    overflow: auto;
    margin: 0 0 10px;
    padding: 8px 10px;
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 6px;
    font: calc(12px * var(--ui-scale)) var(--mono);
    white-space: pre-wrap;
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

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
    validMountPath,
    type Profile,
    type Settings,
    type SettingsData,
    type UiFont,
  } from "./settings.svelte";
  import { THEMES, themeById } from "./themes";
  import {
    awsProfiles,
    claudeLoginRemove,
    claudeLoginSet,
    claudeLoginStatus,
    sandboxPolicy,
    sandboxPolicyRemove,
    sandboxPolicySet,
    sandboxStatus,
  } from "./ipc";
  import { explainSbx, needsSignIn } from "./sbx-errors";
  import { parseRules, shortHost } from "./sbx-rules";
  import AgentIcon from "./AgentIcon.svelte";
  import Info from "./Info.svelte";
  import { open as openDialog } from "@tauri-apps/plugin-dialog";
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

  /** Adds a folder (read-only) to a sandboxed profile, picked in the system dialog. */
  async function addFolder(p: Profile) {
    const picked = await openDialog({ directory: true, title: "A folder for the sandbox" });
    if (typeof picked !== "string") return;
    if (!validMountPath(picked)) return void (hostError = `Docker Sandboxes can't take this path: ${picked}`);
    hostError = null;
    if (!p.sandboxMounts.some((m) => m.path === picked)) p.sandboxMounts.push({ path: picked, write: false });
  }

  /** Whether a Claude subscription login for sandboxes is stored. */
  let claudeLogin = $state<boolean | undefined>(undefined);
  let loginToken = $state("");
  let loginMessage = $state<string | null>(null);
  $effect(() => {
    if ((section !== "sandbox" && section !== "sessions") || claudeLogin !== undefined) return;
    claudeLoginStatus().then(
      (s) => (claudeLogin = s),
      () => (claudeLogin = false),
    );
  });
  async function storeClaudeLogin() {
    try {
      await claudeLoginSet(loginToken.trim());
      claudeLogin = true;
      loginToken = "";
      loginMessage = null;
    } catch (e) {
      loginMessage = String(e);
    }
  }
  async function removeClaudeLogin() {
    try {
      await claudeLoginRemove();
      claudeLogin = false;
    } catch (e) {
      loginMessage = String(e);
    }
  }
  /** The host's AWS profiles; null when there are none (no CLI). */
  let awsList = $state<string[] | null | undefined>(undefined);
  $effect(() => {
    if (section !== "sessions" || awsList !== undefined) return;
    awsProfiles().then(
      (l) => (awsList = l.length ? l : null),
      () => (awsList = null),
    );
  });

  // Sandbox: what's installed, whether it's set up, and sbx's global rules.
  let sbx = $state<{ sbx: string | null; sbxVersion: string | null } | undefined>(undefined);
  let policy = $state<string | null>(null);
  /** The rules laid out, when sbx gave JSON (an older sbx gives a table: shown as is). */
  const rules = $derived(policy === null ? null : parseRules(policy));
  /** Why reading the rules failed (sbx's error), if it did. */
  let policyError = $state<string | null>(null);
  let policyHost = $state("");
  let policyBusy = $state(false);
  let policyMessage = $state<string | null>(null);

  const SETUP_STEPS = [
    { id: "install", title: "Install sbx" },
    { id: "login", title: "Sign in to Docker" },
    { id: "policy", title: "Choose the Balanced network policy" },
  ] as const;
  /** The first setup step left, "ready" when there's none. */
  const sbxSetup = $derived.by(() => {
    if (sbx === undefined) return "checking";
    if (!sbx.sbx) return "install";
    if (policy === null && policyError === null) return "checking";
    if (policyError !== null && needsSignIn(policyError)) return "login";
    if (policyError !== null && /network policy has not been initialized/i.test(policyError)) return "policy";
    return "ready";
  });
  /** An sbx error the steps don't explain (e.g. its service isn't answering). */
  const sbxProblem = $derived(sbxSetup === "ready" && policyError ? explainSbx(policyError) : null);
  /** `sbx version v0.56.0 2b95… (build …)` → `v0.56.0`. */
  const sbxShortVersion = (v: string | null) => v?.match(/v\d+\.\d+\.\d+\S*/)?.[0] ?? "installed";

  function checkSbx() {
    sandboxStatus().then(
      (s) => {
        sbx = s;
        if (s.sbx) loadPolicy();
      },
      () => (sbx = { sbx: null, sbxVersion: null }),
    );
  }
  function recheckSbx() {
    // The effect below asks again.
    sbx = undefined;
    policy = policyError = null;
  }
  $effect(() => {
    if (section !== "sandbox" && section !== "sessions") return;
    if (sbx === undefined) untrack(checkSbx);
  });

  function loadPolicy() {
    sandboxPolicy().then(
      (p) => {
        policy = p || "(no rules)";
        policyError = null;
      },
      (e) => {
        policy = null;
        policyError = String(e);
      },
    );
  }

  /** Allow or block the typed host, or drop a rule (its ×), through `sbx policy`. */
  async function changePolicy(action: "allow" | "deny" | "remove", host = policyHost.trim()) {
    if (!validHost(host)) return void (policyMessage = `Not a host name or address: ${host || "(empty)"}`);
    policyBusy = true;
    try {
      const out = action === "remove" ? await sandboxPolicyRemove(host) : await sandboxPolicySet(action === "allow", host);
      policyMessage = out || "Done.";
      if (action !== "remove") policyHost = "";
      loadPolicy();
    } catch (e) {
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
    draft.profiles.push({ id: newId(), name: "", command: "", resume: "", enabled: true, mcp: false, sandbox: "host", sandboxAllow: [], sandboxDeny: [], awsProfile: "", awsRegion: "", sandboxMounts: [] });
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
          <label class="row check">
            <input type="checkbox" bind:checked={draft.mcpServer} />
            <span>Orangery's MCP server</span>
            {#if settings.mcpRunning !== draft.mcpServer}<span class="muted">applies after a restart</span>{/if}
            <Info label="About Orangery's MCP server">
              Lets agents read what you selected in the preview and show you files, on 127.0.0.1 with a
              token per tab. It also brings <code>$EDITOR</code> and the <code>orangery</code> command into
              sandboxes, and AWS for them. Off: none of it, here or in any sandbox (for policies that
              allow local MCP servers only in a sandbox). For other agents on this computer, point their
              MCP settings at <code>$ORANGERY_MCP_URL</code> with the header
              <code>Authorization: Bearer $ORANGERY_MCP_TOKEN</code>, or pass the config file
              <code>$ORANGERY_MCP_CONFIG</code>; every session has these variables.
            </Info>
          </label>

          <h3 class="sub">Notifications</h3>
          <label class="row check">
            <input type="checkbox" bind:checked={draft.notifications} />
            <span>Notify me when a session I can't see needs me</span>
            <Info label="About notifications">
              Orangery understands the signals agents send: terminal notifications (OSC 9, 777 and 99), the
              bell, and progress reports (OSC 9;4). For programs that send none, a long burst of output
              followed by silence counts too. In Claude Code, set <code>/config</code> → Notifications to
              “iTerm2” or “Terminal bell” so its questions reach you.
            </Info>
          </label>
        {:else if section === "sessions"}
          <h3>
            Session profiles
            <Info label="About session profiles">
              Each profile opens a terminal tab: by default its command is typed into your login shell, so
              your PATH applies. Leave the command empty for a plain shell. Tick a profile to show it in
              the + menu; the first one opens with {mod}T.
            </Info>
          </h3>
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
                  <span
                    >Resume with
                    <Info label="About resuming">
                      Runs instead of the command when a tab comes back after a restart (e.g.
                      <code>codex resume --last</code>). Claude tabs each reopen their own conversation.
                    </Info></span
                  >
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

                <div class="field">
                  <span
                    >Runs in
                    <Info label="About running in a sandbox">
                      A Docker Sandbox is a microVM per tab that sees only the session's folder (and the folders
                      you add), with network access set by rules (<code>sbx</code>, installed separately; see
                      Sandbox). While Orangery's MCP server is on, Orangery comes along: <code>$EDITOR</code> and a
                      <code>orangery</code> command (open, edit, selection, status) from a read-only folder, plus
                      an allow rule for Orangery's port on that sandbox only.
                    </Info></span
                  >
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
                {#if forced}<p class="help small">Required: agents must run in a sandbox (Settings › Sandbox).</p>{/if}
                {#if boxed}
                  <h4 class="perm">Permissions</h4>
                  <div class="field top">
                    <span
                      >Files
                      <Info label="About files in the sandbox">
                        The session's folder is always there, read and write, at the same path. Folders you add
                        appear at their own path too, read-only unless you allow writing. They're given when a
                        tab's sandbox is created, so tabs that come back after a restart keep what they had.
                        The whole disk and your home folder can't be added.
                      </Info></span
                    >
                    <div class="mounts">
                      <div class="mount"><span>Session folder</span><span class="muted">read and write</span></div>
                      {#each p.sandboxMounts as m, j (m.path)}
                        <div class="mount">
                          <code title={m.path}>{m.path}</code>
                          <div class="segmented compact" role="radiogroup" aria-label="Access to {m.path}">
                            <button type="button" role="radio" aria-checked={!m.write} class:on={!m.write} onclick={() => (m.write = false)}
                              >Read</button
                            >
                            <button type="button" role="radio" aria-checked={m.write} class:on={m.write} onclick={() => (m.write = true)}
                              >Read and write</button
                            >
                          </div>
                          <button type="button" class="x" title="Remove {m.path}" onclick={() => p.sandboxMounts.splice(j, 1)}>×</button>
                        </div>
                      {/each}
                      <div><button type="button" onclick={() => addFolder(p)}>Add folder…</button></div>
                    </div>
                  </div>
                  {#each [{ key: "sandboxAllow", label: "Allowed hosts", hint: "e.g. registry.npmjs.org, 192.168.1.10:1234" }, { key: "sandboxDeny", label: "Blocked hosts", hint: "e.g. *.example.com" }] as list (list.key)}
                    {@const hosts = p[list.key as "sandboxAllow" | "sandboxDeny"]}
                    <div class="field top">
                      <span
                        >{list.label}
                        {#if list.key === "sandboxAllow"}
                          <Info label="About network access">
                            On top of the rules for all sandboxes under Sandbox (the Balanced policy already
                            allows common developer services). A host, a <code>*.</code> wildcard or an address,
                            optionally with a port. Press Enter to add. Agents can also ask you for a host while
                            they work.
                          </Info>
                        {/if}</span
                      >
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
                    <span
                      >AWS
                      <Info label="About AWS in the sandbox">
                        Requests are signed again on this computer with the chosen profile's credentials (SSO
                        and roles work); the sandbox only gets a placeholder key. Calls that would hand it
                        credentials of its own (<code>sts:AssumeRole</code>, <code>iam:CreateAccessKey</code>, …)
                        are refused. Everything else the profile allows works, so use a dedicated, minimal role.
                        Needs Orangery's MCP server (General).
                      </Info></span
                    >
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
                      {#if !draft.mcpServer}
                        <span class="muted">needs Orangery's MCP server</span>
                      {:else if awsList === null}
                        <span class="muted">no AWS profiles on this computer</span>
                      {:else if p.awsProfile && !validAwsRegion(p.awsRegion)}
                        <span class="error">Set a region.</span>
                      {/if}
                    </div>
                  </div>
                  {#if run.sandbox?.agent === "claude"}
                    <div class="field">
                      <span
                        >Claude login
                        <Info label="About Claude's login in sandboxes">
                          Each tab gets a fresh sandbox, so Claude would ask you to log in every time. Store a
                          token for your subscription once under Sandbox and every Claude sandbox starts signed
                          in.
                        </Info></span
                      >
                      {#if claudeLogin}
                        <span>Your subscription <span class="muted">(stored under Sandbox)</span></span>
                      {:else}
                        <a href="#sandbox" onclick={(e) => (e.preventDefault(), (section = "sandbox"))}>Set up under Sandbox</a>
                      {/if}
                    </div>
                  {/if}
                  <h4 class="perm">Orangery</h4>
                {/if}
                {#if boxed ? MCP_AGENTS.includes(p.id) && p.id !== "pi" : MCP_AGENTS.includes(p.id)}
                  <label class="field check">
                    <span>MCP</span>
                    <input
                      type="checkbox"
                      bind:checked={p.mcp}
                      disabled={!draft.mcpServer}
                      aria-label="Connect {p.name || 'profile'} to Orangery's MCP server"
                    />
                    {#if !draft.mcpServer}<span class="muted">Orangery's MCP server is off (General)</span>{/if}
                    <Info label="About MCP for this agent">
                      Lets it read what you selected in the preview and show you files, through Orangery's MCP
                      server (127.0.0.1, a token per tab).
                    </Info>
                  </label>
                {/if}

                <dl class="runs" aria-label="What a new {p.name || 'profile'} tab runs">
                  {#if run.sandbox?.error}
                    <dt>Can't run</dt>
                    <dd class="error">{run.sandbox.error}</dd>
                  {:else if run.sandbox}
                    {@const extra = run.sandbox.mcp ? ["<Orangery's MCP config>"] : []}
                    {#if run.sandbox.aws}
                      <dt>AWS</dt>
                      <dd>signed on this computer as <code>{run.sandbox.aws.profile}</code> ({run.sandbox.aws.region})</dd>
                    {/if}
                    {@const argv = (args: string[]) =>
                      [
                        "sbx run --name orangery-<tab id>",
                        run.sandbox!.agent,
                        "<folder>",
                        ...(run.sandbox!.mounts ?? []).map((m) => (m.write ? m.path : `${m.path}:ro`)),
                        ...(run.sandbox!.inject ? ["<Orangery's files>:ro"] : []),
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
        {:else if section === "sandbox"}
          <h3>
            Sandbox
            <Info label="About Docker Sandboxes">
              Agents can run in a Docker Sandbox: a microVM per tab that sees only the session's folder, with
              network access set by rules. Orangery doesn't ship it, and Docker Desktop isn't needed. Choose
              which profiles use it under Sessions.
            </Info>
          </h3>
          {#if sbxSetup === "checking"}
            <p class="muted">Checking Docker Sandboxes…</p>
          {:else if sbxSetup !== "ready"}
            <h3 class="sub">Set up Docker Sandboxes</h3>
            <p class="help">Once per computer account, in a terminal tab:</p>
            <ol class="steps" aria-label="Setup steps">
              {#each SETUP_STEPS as step, i (step.id)}
                {@const done = SETUP_STEPS.findIndex((s) => s.id === sbxSetup) > i}
                {@const current = step.id === sbxSetup}
                <li class:done class:current aria-current={current ? "step" : undefined}>
                  <span class="mark" aria-hidden="true">{done ? "✓" : i + 1}</span>
                  <div>
                    <strong>{step.title}</strong>{#if done}<span class="muted"> · done</span>{/if}
                    {#if step.id === "install"}
                      {#if done && sbx?.sbx}<span class="muted"> ({sbxShortVersion(sbx.sbxVersion)}, {sbx.sbx})</span>{/if}
                      {#if !done}
                        <p class="help small">
                          macOS: <code>brew trust docker/tap &amp;&amp; brew install docker/tap/sbx</code><br />
                          Windows: <code>winget install -h Docker.sbx</code> · Ubuntu: <code>sudo apt install docker-sbx</code>
                        </p>
                      {/if}
                    {:else if step.id === "login"}
                      {#if !done}
                        <p class="help small"><code>sbx login</code> (opens Docker's sign-in in your browser)</p>
                      {/if}
                    {:else if !done}
                      <p class="help small">
                        <code>sbx policy init balanced</code> (common developer services allowed, everything else
                        blocked until you allow it)
                      </p>
                    {/if}
                  </div>
                </li>
              {/each}
            </ol>
            {#if sbxProblem}<p class="help small">{sbxProblem}</p>{/if}
            <button type="button" onclick={recheckSbx}>Check again</button>
            {#if draft.requireSandbox}
              <label class="row check">
                <span>Agents must run in a sandbox</span>
                <input type="checkbox" bind:checked={draft.requireSandbox} />
                <span class="muted">On: agent tabs won't start until the setup is done</span>
              </label>
            {/if}
          {:else}
            <div class="row">
              <span>Docker Sandboxes</span>
              <span>{sbxShortVersion(sbx?.sbxVersion ?? null)} <span class="muted">({sbx?.sbx})</span></span>
            </div>
            <label class="row check">
              <input type="checkbox" bind:checked={draft.requireSandbox} />
              <span>Agents must run in a sandbox</span>
              <Info label="About requiring a sandbox">
                Claude, Codex, opencode and other agents then never start on this computer; plain shells
                still do.
              </Info>
            </label>
            <div class="row">
              <span
                >Claude login
                <Info label="About Claude's login in sandboxes">
                  Each tab gets a fresh sandbox, so Claude would ask you to log in every time. Run
                  <code>claude setup-token</code> once in a terminal tab here (it opens your browser and makes a
                  one-year token for your subscription) and paste the token. Orangery keeps it in a file only you
                  can read and hands it to Claude in each sandbox, never on a command line. Like a
                  <code>/login</code>, the token is then inside the sandbox: revoke it on claude.ai if one may
                  have leaked it. Stored right away, outside Save.
                </Info></span
              >
              {#if claudeLogin}
                <span>Stored</span>
                <button type="button" onclick={removeClaudeLogin}>Remove</button>
              {:else}
                <input
                  type="password"
                  class="mono"
                  bind:value={loginToken}
                  placeholder="token from claude setup-token"
                  aria-label="Claude token"
                  autocomplete="off"
                  spellcheck="false"
                />
                <button type="button" disabled={!loginToken.trim()} onclick={storeClaudeLogin}>Store</button>
              {/if}
            </div>
            {#if loginMessage}<p class="error small">{loginMessage}</p>{/if}

            <h3 class="sub">
              Network rules for all sandboxes
              <Info label="About the network rules">
                sbx's own policy (<code>sbx policy</code>), shared by every sandbox and applied right away,
                outside Save. Each profile can add its own under Sessions.
              </Info>
            </h3>
            {#if rules}
              <h4>Your rules</h4>
              {#if rules.own.length}
                <ul class="rules" aria-label="Your network rules">
                  {#each rules.own as r (`${r.allow}${r.host}`)}
                    <li class:inactive={!r.active}>
                      <span class="decision" class:deny={!r.allow}>{r.allow ? "Allowed" : "Blocked"}</span>
                      <code>{shortHost(r.host)}</code>
                      {#if !r.active}<span class="muted">inactive</span>{/if}
                      <button
                        type="button"
                        class="x"
                        title="Remove the rule for {r.host}"
                        aria-label="Remove the rule for {r.host}"
                        disabled={policyBusy}
                        onclick={() => changePolicy("remove", r.host)}>×</button
                      >
                    </li>
                  {/each}
                </ul>
              {:else}
                <p class="help">None yet: only the built-in ones below apply.</p>
              {/if}
            {:else}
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
                onkeydown={(e) => {
                  if (e.key === "Enter" && !policyBusy) changePolicy("allow");
                }}
              />
              <button type="button" disabled={policyBusy} onclick={() => changePolicy("allow")}>Allow</button>
              <button type="button" disabled={policyBusy} onclick={() => changePolicy("deny")}>Block</button>
            </div>
            {#if policyMessage}<p class="help small">{policyMessage}</p>{/if}
            {#if rules && (rules.groups.length || rules.fallback)}
              <h4>
                Built in
                <Info label="About the built-in rules">
                  From the policy chosen with <code>sbx policy init</code> (Balanced: common developer
                  services). Your rules above come first; a Block there wins over these.
                </Info>
              </h4>
              <div class="groups" aria-label="Built-in network rules">
                {#each rules.groups as g (g.id)}
                  <details class:inactive={!g.active}>
                    <summary>
                      <span class="decision" class:deny={!g.allow}>{g.allow ? "Allowed" : "Blocked"}</span>
                      {g.title}
                      <span class="muted">{g.hosts.length} {g.hosts.length === 1 ? "host" : "hosts"}{g.active ? "" : ", inactive"}</span>
                    </summary>
                    <ul class="hosts-list">
                      {#each g.hosts as h, i (i)}<li><code>{shortHost(h)}</code></li>{/each}
                    </ul>
                  </details>
                {/each}
                {#if rules.fallback}
                  <p class="fallback">
                    <span class="decision" class:deny={rules.fallback === "deny"}>{rules.fallback === "deny" ? "Blocked" : "Allowed"}</span>
                    Everything else
                  </p>
                {/if}
              </div>
            {/if}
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
            <input type="checkbox" bind:checked={draft.editorVim} />
            <span>Vim keys</span>
            <Info label="About vim keys">
              In the editor (<code>:w</code> saves, <code>:q</code> closes the file) and the preview (<code>i</code>
              edits, <code>j</code>/<code>k</code>, <code>gg</code>/<code>G</code>). All shortcuts are under Shortcuts.
            </Info>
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
    display: flex;
    gap: 8px;
  }
  .field.check > span:first-child {
    width: 110px;
    flex: none;
  }
  h3,
  .field > span:first-child,
  .row > span:first-child {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }
  h4.perm {
    margin: 18px 0 8px;
    padding-top: 10px;
    border-top: 1px solid var(--border);
  }
  .mounts {
    display: grid;
    gap: 6px;
    min-width: 0;
  }
  .mount {
    display: flex;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }
  .mount code {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    direction: rtl;
    text-align: left;
  }
  .segmented.compact button {
    padding: 1px 8px;
    font-size: calc(12px * var(--ui-scale));
  }
  .mount .x {
    padding: 0 6px;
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
  .steps {
    list-style: none;
    margin: 0 0 14px;
    padding: 0;
    display: grid;
    gap: 10px;
  }
  .steps li {
    display: flex;
    gap: 10px;
    align-items: flex-start;
    color: var(--muted);
  }
  .steps li.current {
    color: var(--fg);
  }
  .steps .mark {
    flex: none;
    width: 22px;
    height: 22px;
    border-radius: 50%;
    display: grid;
    place-items: center;
    font-size: 0.8em;
    border: 1px solid var(--border);
  }
  .steps li.current .mark {
    border-color: var(--link);
    color: var(--link);
  }
  .steps li.done .mark {
    background: var(--git-added);
    border-color: var(--git-added);
    color: var(--bg);
  }
  .steps p {
    margin: 4px 0 0;
  }
  .rules {
    list-style: none;
    margin: 0 0 10px;
    padding: 0;
    border: 1px solid var(--border);
    border-radius: 6px;
  }
  .rules li {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 4px 6px 4px 10px;
  }
  .rules li + li {
    border-top: 1px solid var(--border);
  }
  .rules li code {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .rules .x {
    padding: 0 6px;
  }
  .inactive {
    opacity: 0.6;
  }
  .decision {
    flex: none;
    min-width: calc(58px * var(--ui-scale));
    padding: 1px 6px;
    border-radius: 4px;
    text-align: center;
    font-size: calc(11px * var(--ui-scale));
    color: var(--git-added);
    border: 1px solid currentColor;
  }
  .decision.deny {
    color: var(--git-deleted);
  }
  .muted {
    color: var(--muted);
    font-size: calc(12px * var(--ui-scale));
  }
  .groups {
    border: 1px solid var(--border);
    border-radius: 6px;
  }
  .groups details + details,
  .groups .fallback {
    border-top: 1px solid var(--border);
  }
  .groups summary,
  .groups .fallback {
    display: flex;
    align-items: center;
    gap: 10px;
    margin: 0;
    padding: 5px 10px;
  }
  .groups summary {
    cursor: pointer;
    list-style: none;
  }
  .groups summary::-webkit-details-marker {
    display: none;
  }
  .groups summary::before {
    content: "▸";
    width: 0.8em;
    margin-right: -4px;
    color: var(--muted);
  }
  .groups details[open] summary::before {
    content: "▾";
  }
  .groups .fallback::before {
    content: "";
    width: 0.8em;
    margin-right: -4px;
  }
  .groups summary .muted {
    margin-left: auto;
  }
  .hosts-list {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 14px;
    margin: 0;
    padding: 2px 10px 8px calc(16px + 58px * var(--ui-scale) + 10px);
    list-style: none;
    max-height: 180px;
    overflow: auto;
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

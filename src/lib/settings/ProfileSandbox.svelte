<script lang="ts">
  import { agentOfSandbox, LOGIN_AGENT } from "../agents";
  import Info from "../Info.svelte";
  import type { SessionProfile } from "../session-store.svelte";
  import { awsDefaultOf, MAX_AWS_PROFILES, validAwsRegion } from "../aws-profiles";
  import type { SettingsDialogState } from "./dialog-state.svelte";

  /** The shown profile's sandbox permissions: folders, hosts, AWS, Claude's login. */
  let { state, run }: { state: SettingsDialogState; run: SessionProfile } = $props();
  // Read through the state, not passed as a prop: the fields below edit it.
  const p = $derived(state.current!);
  const awsNeedsFix = $derived(p.awsProfiles.some((a) => !validAwsRegion(a.region)));
  const claudeLogin = $derived(
    !!LOGIN_AGENT && !!run.sandbox && agentOfSandbox(run.sandbox.agent) === LOGIN_AGENT && state.claudeLogin,
  );
  /** What the collapsed Credentials show: short enough for one line, the names in its tooltip. */
  const n = $derived(p.awsProfiles.length);
  const credsSummary = $derived(
    [n && `${n} AWS profile${n === 1 ? "" : "s"}`, claudeLogin && "Claude login"].filter(Boolean).join(" · ") || "none",
  );
  // Collapsed unless something needs fixing: opened for a missing region, and never closed
  // by the code (an `open` attribute bound to the check closed it while a region was typed).
  let creds: HTMLDetailsElement;
  $effect(() => {
    if (awsNeedsFix) creds.open = true;
  });
</script>

<h4 class="perm">Permissions</h4>
<div class="field top">
  <span>
    Files
    <Info label="About files in the sandbox">
      The session's folder is always there, read and write, at the same path. Folders you add appear at their own path
      too, read-only unless you allow writing. They're given when a tab's sandbox is created, so tabs that come back
      after a restart keep what they had. The whole disk and your home folder can't be added.
    </Info>
  </span>
  <div class="mounts">
    <div class="mount"><span>Session folder</span><span class="muted">read and write</span></div>
    {#each p.sandboxMounts as m, j (m.path)}
      <div class="mount">
        <code title={m.path}>{m.path}</code>
        <div class="segmented compact" role="radiogroup" aria-label="Access to {m.path}">
          <button
            type="button"
            role="radio"
            aria-checked={!m.write}
            class:on={!m.write}
            onclick={() => (m.write = false)}
          >
            Read
          </button>
          <button type="button" role="radio" aria-checked={m.write} class:on={m.write} onclick={() => (m.write = true)}>
            Read and write
          </button>
        </div>
        <button type="button" class="x" title="Remove {m.path}" onclick={() => p.sandboxMounts.splice(j, 1)}>×</button>
      </div>
    {/each}
    <div><button type="button" onclick={() => state.addFolder(p)}>Add folder…</button></div>
  </div>
</div>
{#each [{ key: "sandboxAllow", label: "Allowed hosts", hint: "e.g. registry.npmjs.org, 192.168.1.10:1234" }, { key: "sandboxDeny", label: "Blocked hosts", hint: "e.g. *.example.com" }] as list (list.key)}
  {@const hosts = p[list.key as "sandboxAllow" | "sandboxDeny"]}
  <div class="field top">
    <span>
      {list.label}
      {#if list.key === "sandboxAllow"}
        <Info label="About network access">
          On top of the rules for all sandboxes under Sandbox (the Balanced policy already allows common developer
          services). A host, a <code>*.</code> wildcard or an address, optionally with a port. Press Enter to add. Agents
          can also ask you for a host while they work.
        </Info>
      {/if}
    </span>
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
          if (state.addHost(hosts, e.currentTarget.value.trim())) e.currentTarget.value = "";
        }}
      />
    </div>
  </div>
{/each}
{#if state.hostError}<p class="error small">{state.hostError}</p>{/if}
<!-- Credentials are collapsed unless something there needs fixing. -->
<details class="creds" bind:this={creds}>
  <summary>
    Credentials
    <span class="muted" title={p.awsProfiles.map((a) => a.profile).join(", ") || undefined}>{credsSummary}</span>
  </summary>
  <div class="credsbody">
    <div class="field top">
      <span>
        AWS
        <Info label="About AWS in the sandbox">
          Requests are signed again on this computer with the chosen profiles' credentials (SSO and roles work); the
          sandbox only gets placeholder keys. The agent picks a profile by its name (<code>--profile</code>,
          <code>AWS_PROFILE</code>), else it gets the default. Calls that would hand it credentials of its own (<code>
            sts:AssumeRole
          </code>, <code>iam:CreateAccessKey</code>, …) are refused. Everything else the profiles allow works, so use
          dedicated, minimal roles. Needs Orangery's MCP server (General).
        </Info>
      </span>
      <div class="awslist">
        {#each p.awsProfiles as a, j (j)}
          {@const isDefault = awsDefaultOf(p.awsProfiles, p.awsDefault) === a.profile}
          <div class="awsrow">
            <select
              value={a.profile}
              aria-label="AWS profile {j + 1}"
              disabled={!state.draft.mcpServer}
              onchange={(e) => state.renameAws(p, j, e.currentTarget.value)}
            >
              {#each state.awsList ?? [] as name (name)}
                <option value={name} disabled={name !== a.profile && p.awsProfiles.some((o) => o.profile === name)}>
                  {name}
                </option>
              {/each}
              {#if !(state.awsList ?? []).includes(a.profile)}<option value={a.profile}>{a.profile}</option>{/if}
            </select>
            <button type="button" class="x" title="Remove {a.profile}" onclick={() => state.removeAws(p, j)}>×</button>
            <input
              class="mono region"
              bind:value={a.region}
              placeholder="eu-central-1"
              aria-label="Region for {a.profile}"
              spellcheck="false"
              autocapitalize="off"
              autocomplete="off"
              disabled={!state.draft.mcpServer}
            />
            <label class="def" title="Used when the agent names no profile">
              <input
                type="radio"
                name="aws-default-{p.id}"
                checked={isDefault}
                aria-label="Default: {a.profile}"
                disabled={!state.draft.mcpServer || p.awsProfiles.some((o) => o.profile === "default")}
                onchange={() => (p.awsDefault = a.profile)}
              />
              default
            </label>
          </div>
          {#if !validAwsRegion(a.region)}<span class="error small">Set a region for {a.profile}.</span>{/if}
        {/each}
        <div class="awsadd">
          <button
            type="button"
            disabled={!state.draft.mcpServer ||
              !state.awsList ||
              p.awsProfiles.length >= MAX_AWS_PROFILES ||
              state.awsList.every((n) => p.awsProfiles.some((a) => a.profile === n))}
            onclick={() => state.addAws(p)}
          >
            Add AWS profile
          </button>
          {#if !state.draft.mcpServer}
            <span class="muted">needs Orangery's MCP server</span>
          {:else if state.awsList === null}
            <span class="muted">no AWS profiles on this computer</span>
          {/if}
        </div>
        {#if p.awsProfiles.length}
          <p class="muted small">
            Each profile you add widens what the sandboxed agent can do in AWS: it may use all of them.
          </p>
        {/if}
      </div>
    </div>
    {#if LOGIN_AGENT && run.sandbox && agentOfSandbox(run.sandbox.agent) === LOGIN_AGENT}
      <div class="field">
        <span>
          Claude login
          <Info label="About Claude's login in sandboxes">
            Each tab gets a fresh sandbox, so Claude would ask you to log in every time. Store a token for your
            subscription once under Sandbox and every Claude sandbox starts signed in.
          </Info>
        </span>
        {#if state.claudeLogin}
          <span>Your subscription <span class="muted">(stored under Sandbox)</span></span>
        {:else}
          <a href="#sandbox" onclick={(e) => (e.preventDefault(), (state.section = "sandbox"))}>Set up under Sandbox</a>
        {/if}
      </div>
    {/if}
  </div>
</details>

<style>
  .creds {
    margin: 10px 0 0;
    border-top: 1px solid var(--border);
  }
  .creds summary {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 10px 0 2px;
    color: var(--muted);
    font-size: calc(12px * var(--ui-scale));
    font-weight: 500;
    cursor: pointer;
    list-style: none;
  }
  .creds summary::-webkit-details-marker {
    display: none;
  }
  /* A chevron drawn with borders, so its size doesn't depend on the font's triangle. */
  .creds summary::before {
    content: "";
    flex: none;
    width: 7px;
    height: 7px;
    margin: 0 3px 0 2px;
    border-right: 1.5px solid currentColor;
    border-bottom: 1.5px solid currentColor;
    transform: rotate(-45deg);
    transition: transform 0.12s;
  }
  .creds[open] summary::before {
    transform: translateY(-2px) rotate(45deg);
  }
  .creds summary:hover {
    color: var(--fg);
  }
  .creds summary .muted {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-weight: 400;
  }
  .credsbody {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding-top: 6px;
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
  .awslist {
    display: grid;
    gap: 6px;
    min-width: 0;
  }
  /* A profile per two lines, so a long profile name has the full width:
     the profile and its remove button, then its region and the default choice. */
  .awsrow {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    gap: 4px 6px;
    align-items: center;
    min-width: 0;
  }
  .awsrow + .awsrow,
  .awsrow + .error + .awsrow {
    padding-top: 6px;
    border-top: 1px solid var(--border);
  }
  .awsadd {
    display: flex;
    align-items: center;
    gap: 6px;
    min-width: 0;
  }
  .awsrow select {
    min-width: 0;
    text-overflow: ellipsis;
  }
  .awsrow .region {
    min-width: 0;
  }
  .awsrow .def {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    white-space: nowrap;
  }
  .awsrow .x {
    padding: 0 6px;
    justify-self: end;
  }
  /* The dialog indents .small under the label column; here it is already in the value column. */
  .awslist .small {
    margin: 0;
  }
  .awsadd button {
    flex: none;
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
</style>

<script lang="ts">
  import { agentOfSandbox, LOGIN_AGENT } from "../agents";
  import Info from "../Info.svelte";
  import type { SessionProfile } from "../session-store.svelte";
  import { validAwsRegion } from "../settings.svelte";
  import type { SettingsDialogState } from "./dialog-state.svelte";

  /** The shown profile's sandbox permissions: folders, hosts, AWS, Claude's login. */
  let { state, run }: { state: SettingsDialogState; run: SessionProfile } = $props();
  // Read through the state, not passed as a prop: the fields below edit it.
  const p = $derived(state.current!);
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
<div class="field">
  <span>
    AWS
    <Info label="About AWS in the sandbox">
      Requests are signed again on this computer with the chosen profile's credentials (SSO and roles work); the sandbox
      only gets a placeholder key. Calls that would hand it credentials of its own (<code>sts:AssumeRole</code>,
      <code>iam:CreateAccessKey</code>, …) are refused. Everything else the profile allows works, so use a dedicated,
      minimal role. Needs Orangery's MCP server (General).
    </Info>
  </span>
  <div class="aws">
    <select bind:value={p.awsProfile} aria-label="AWS profile" disabled={!state.draft.mcpServer}>
      <option value="">Off</option>
      {#each state.awsList ?? [] as name (name)}<option value={name}>{name}</option>{/each}
      {#if p.awsProfile && !(state.awsList ?? []).includes(p.awsProfile)}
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
    {#if !state.draft.mcpServer}
      <span class="muted">needs Orangery's MCP server</span>
    {:else if state.awsList === null}
      <span class="muted">no AWS profiles on this computer</span>
    {:else if p.awsProfile && !validAwsRegion(p.awsRegion)}
      <span class="error">Set a region.</span>
    {/if}
  </div>
</div>
{#if LOGIN_AGENT && run.sandbox && agentOfSandbox(run.sandbox.agent) === LOGIN_AGENT}
  <div class="field">
    <span>
      Claude login
      <Info label="About Claude's login in sandboxes">
        Each tab gets a fresh sandbox, so Claude would ask you to log in every time. Store a token for your subscription
        once under Sandbox and every Claude sandbox starts signed in.
      </Info>
    </span>
    {#if state.claudeLogin}
      <span>Your subscription <span class="muted">(stored under Sandbox)</span></span>
    {:else}
      <a href="#sandbox" onclick={(e) => (e.preventDefault(), (state.section = "sandbox"))}>Set up under Sandbox</a>
    {/if}
  </div>
{/if}

<style>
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
</style>

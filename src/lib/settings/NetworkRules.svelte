<script lang="ts">
  import Chevron from "../Chevron.svelte";
  import Info from "../Info.svelte";
  import { shortHost } from "../sbx-rules";
  import type { SettingsDialogState } from "./dialog-state.svelte";

  /** sbx's own network policy, shared by every sandbox: the user's rules and the built-in ones. */
  let { state }: { state: SettingsDialogState } = $props();
</script>

<h3 class="sub">
  Network rules for all sandboxes
  <Info label="About the network rules">
    sbx's own policy (<code>sbx policy</code>), shared by every sandbox and applied right away, outside Save. Each
    profile can add its own under Sessions.
  </Info>
</h3>
{#if state.rules}
  <h4>Your rules</h4>
  {#if state.rules.own.length}
    <ul class="rules" aria-label="Your network rules">
      {#each state.rules.own as r (`${r.allow}${r.host}`)}
        <li class:inactive={!r.active}>
          <span class="decision" class:deny={!r.allow}>{r.allow ? "Allowed" : "Blocked"}</span>
          <code>{shortHost(r.host)}</code>
          {#if !r.active}<span class="muted">inactive</span>{/if}
          <button
            type="button"
            class="x"
            title="Remove the rule for {r.host}"
            aria-label="Remove the rule for {r.host}"
            disabled={state.policyBusy}
            onclick={() => state.changePolicy("remove", r.host)}
          >
            ×
          </button>
        </li>
      {/each}
    </ul>
  {:else}
    <p class="help">None yet: only the built-in ones below apply.</p>
  {/if}
{:else}
  <pre class="policy" aria-label="Current network rules">{state.policy ?? "Loading…"}</pre>
{/if}
<div class="row">
  <input
    class="mono"
    bind:value={state.policyHost}
    placeholder="host, e.g. 192.168.1.10 or *.npmjs.org"
    aria-label="Host for a network rule"
    spellcheck="false"
    autocapitalize="off"
    autocomplete="off"
    onkeydown={(e) => {
      if (e.key === "Enter" && !state.policyBusy) state.changePolicy("allow");
    }}
  />
  <button type="button" disabled={state.policyBusy} onclick={() => state.changePolicy("allow")}>Allow</button>
  <button type="button" disabled={state.policyBusy} onclick={() => state.changePolicy("deny")}>Block</button>
</div>
{#if state.policyMessage}<p class="help small">{state.policyMessage}</p>{/if}
{#if state.rules && (state.rules.groups.length || state.rules.fallback)}
  <h4>
    Built in
    <Info label="About the built-in rules">
      From the policy chosen with <code>sbx policy init</code> (Balanced: common developer services). Your rules above come
      first; a Block there wins over these.
    </Info>
  </h4>
  <div class="groups" aria-label="Built-in network rules">
    {#each state.rules.groups as g (g.id)}
      <details class:inactive={!g.active}>
        <summary>
          <span class="arrow"><Chevron /></span>
          <span class="decision" class:deny={!g.allow}>{g.allow ? "Allowed" : "Blocked"}</span>
          {g.title}
          <span class="muted">
            {g.hosts.length}
            {g.hosts.length === 1 ? "host" : "hosts"}{g.active ? "" : ", inactive"}
          </span>
        </summary>
        <ul class="hosts-list">
          {#each g.hosts as h, i (i)}<li><code>{shortHost(h)}</code></li>{/each}
        </ul>
      </details>
    {/each}
    {#if state.rules.fallback}
      <p class="fallback">
        <span class="decision" class:deny={state.rules.fallback === "deny"}>
          {state.rules.fallback === "deny" ? "Blocked" : "Allowed"}
        </span>
        Everything else
      </p>
    {/if}
  </div>
{/if}

<style>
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
  .groups .arrow {
    display: grid;
    margin-right: -4px;
    color: var(--muted);
  }
  .groups details[open] > summary :global(.chevron) {
    transform: rotate(90deg);
  }
  .groups .fallback::before {
    content: "";
    width: 14px;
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
</style>

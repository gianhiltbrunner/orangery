<script lang="ts">
  import Info from "../Info.svelte";
  import { SETUP_STEPS, sbxShortVersion, type SettingsDialogState } from "./dialog-state.svelte";
  import NetworkRules from "./NetworkRules.svelte";

  /** Sandbox: setting up Docker Sandboxes, Claude's login, and the rules for all sandboxes. */
  let { state }: { state: SettingsDialogState } = $props();
</script>

<h3>
  Sandbox
  <Info label="About Docker Sandboxes">
    Agents can run in a Docker Sandbox: a microVM per tab that sees only the session's folder, with network access set
    by rules. Orangery doesn't ship it, and Docker Desktop isn't needed. Choose which profiles use it under Sessions.
  </Info>
</h3>
{#if state.sbxSetup === "checking"}
  <p class="muted">Checking Docker Sandboxes…</p>
{:else if state.sbxSetup !== "ready"}
  <h3 class="sub">Set up Docker Sandboxes</h3>
  <p class="help">Once per computer account, in a terminal tab:</p>
  <ol class="steps" aria-label="Setup steps">
    {#each SETUP_STEPS as step, i (step.id)}
      {@const done = SETUP_STEPS.findIndex((s) => s.id === state.sbxSetup) > i}
      {@const current = step.id === state.sbxSetup}
      <li class:done class:current aria-current={current ? "step" : undefined}>
        <span class="mark" aria-hidden="true">{done ? "✓" : i + 1}</span>
        <div>
          <strong>{step.title}</strong>{#if done}<span class="muted"> · done</span>{/if}
          {#if step.id === "install"}
            {#if done && state.sbx?.sbx}<span class="muted">
                ({sbxShortVersion(state.sbx.sbxVersion)}, {state.sbx.sbx})
              </span>{/if}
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
              <code>sbx policy init balanced</code> (common developer services allowed, everything else blocked until you
              allow it)
            </p>
          {/if}
        </div>
      </li>
    {/each}
  </ol>
  {#if state.sbxProblem}<p class="help small">{state.sbxProblem}</p>{/if}
  <button type="button" onclick={() => state.recheckSbx()}>Check again</button>
  {#if state.draft.requireSandbox}
    <label class="row check">
      <span>Agents must run in a sandbox</span>
      <input type="checkbox" bind:checked={state.draft.requireSandbox} />
      <span class="muted">On: agent tabs won't start until the setup is done</span>
    </label>
  {/if}
{:else}
  <div class="row">
    <span>Docker Sandboxes</span>
    <span>{sbxShortVersion(state.sbx?.sbxVersion ?? null)} <span class="muted">({state.sbx?.sbx})</span></span>
  </div>
  <label class="row check">
    <input type="checkbox" bind:checked={state.draft.requireSandbox} />
    <span>Agents must run in a sandbox</span>
    <Info label="About requiring a sandbox">
      Claude, Codex, opencode and other agents then never start on this computer; plain shells still do.
    </Info>
  </label>
  <div class="row">
    <span>
      Claude login
      <Info label="About Claude's login in sandboxes">
        Each tab gets a fresh sandbox, so Claude would ask you to log in every time. Run
        <code>claude setup-token</code> once in a terminal tab here (it opens your browser and makes a one-year token
        for your subscription) and paste the token. Orangery keeps it in a file only you can read and hands it to Claude
        in each sandbox, never on a command line. Like a
        <code>/login</code>, the token is then inside the sandbox: revoke it on claude.ai if one may have leaked it.
        Stored right away, outside Save.
      </Info>
    </span>
    {#if state.claudeLogin}
      <span>Stored</span>
      <button type="button" onclick={() => state.removeClaudeLogin()}>Remove</button>
    {:else}
      <input
        type="password"
        class="mono"
        bind:value={state.loginToken}
        placeholder="token from claude setup-token"
        aria-label="Claude token"
        autocomplete="off"
        spellcheck="false"
      />
      <button type="button" disabled={!state.loginToken.trim()} onclick={() => state.storeClaudeLogin()}>Store</button>
    {/if}
  </div>
  {#if state.loginMessage}<p class="error small">{state.loginMessage}</p>{/if}

  <NetworkRules {state} />
{/if}

<style>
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
</style>

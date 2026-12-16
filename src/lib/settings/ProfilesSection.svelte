<script lang="ts">
  import { ADAPTERS, detectAgent } from "../agents";
  import AgentIcon from "../AgentIcon.svelte";
  import Info from "../Info.svelte";
  import { DEFAULT_PROVIDER } from "../sandbox-providers";
  import { isAgent, sessionProfile } from "../settings.svelte";
  import { modLabel } from "../shortcuts";
  import type { SettingsDialogState } from "./dialog-state.svelte";
  import ProfileSandbox from "./ProfileSandbox.svelte";

  /** Sessions: the profile list, and the chosen profile's page. */
  let { state }: { state: SettingsDialogState } = $props();
  const mod = modLabel();
</script>

<h3>
  Session profiles
  <Info label="About session profiles">
    Each profile opens a terminal tab: by default its command is typed into your login shell, so your PATH applies.
    Leave the command empty for a plain shell. Tick a profile to show it in the + menu; the first one opens with {mod}T.
  </Info>
</h3>
<div class="profiles">
  <ul class="plist" aria-label="Profiles">
    {#each state.draft.profiles as p, i (p.id)}
      <li class:on={p.id === state.current?.id}>
        <input type="checkbox" bind:checked={p.enabled} aria-label="Enable {p.name || 'profile'}" />
        <button
          type="button"
          class="pick"
          onclick={() => (state.selectedId = p.id)}
          aria-current={p.id === state.current?.id}
        >
          <AgentIcon profile={p} size={16} />
          <span class="pname">{p.name || "(unnamed)"}</span>
          {#if p.sandbox !== "host" || (state.draft.requireSandbox && isAgent(p))}
            <span class="boxed" title="Runs in a Docker Sandbox">sandbox</span>
          {/if}
        </button>
        <span class="actions">
          <button type="button" title="Move up" disabled={i === 0} onclick={() => state.move(i, -1)}>↑</button>
          <button
            type="button"
            title="Move down"
            disabled={i === state.draft.profiles.length - 1}
            onclick={() => state.move(i, 1)}
          >
            ↓
          </button>
          <button type="button" title="Remove" onclick={() => state.removeProfile(i)}>×</button>
        </span>
      </li>
    {/each}
    <li><button type="button" class="add" onclick={() => state.addProfile()}>+ Add profile</button></li>
  </ul>
  {#if state.current}
    {@const p = state.current}
    {@const forced = state.draft.requireSandbox && isAgent(p)}
    {@const boxed = p.sandbox !== "host" || forced}
    {@const kind = detectAgent(p)}
    {@const run = sessionProfile(p, { requireSandbox: state.draft.requireSandbox, mcp: state.draft.mcpServer })}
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
        <span>
          Resume with
          <Info label="About resuming">
            Runs instead of the command when a tab comes back after a restart (e.g.
            <code>codex resume --last</code>). Claude tabs each reopen their own conversation.
          </Info>
        </span>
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
        <span>
          Runs in
          <Info label="About running in a sandbox">
            A Docker Sandbox is a microVM per tab that sees only the session's folder (and the folders you add), with
            network access set by rules (<code>sbx</code>, installed separately; see Sandbox). While Orangery's MCP
            server is on, Orangery comes along: <code>$EDITOR</code> and a
            <code>orangery</code> command (open, edit, selection, status) from a read-only folder, plus an allow rule for
            Orangery's port on that sandbox only.
          </Info>
        </span>
        <div class="segmented" role="radiogroup" aria-label="Runs in">
          <button
            type="button"
            role="radio"
            aria-checked={!boxed}
            class:on={!boxed}
            disabled={forced}
            title={forced ? "Agents must run in a sandbox (Settings > Sandbox)" : ""}
            onclick={() => (p.sandbox = "host")}
          >
            This computer
          </button>
          <button
            type="button"
            role="radio"
            aria-checked={boxed}
            class:on={boxed}
            onclick={() => (p.sandbox = p.sandbox === "host" ? DEFAULT_PROVIDER : p.sandbox)}
          >
            Docker Sandbox
          </button>
        </div>
      </div>
      {#if forced}<p class="help small">Required: agents must run in a sandbox (Settings › Sandbox).</p>{/if}
      {#if boxed}
        <ProfileSandbox {state} {run} />
        <h4 class="perm">Orangery</h4>
      {/if}
      {#if kind && (!boxed || ADAPTERS[kind].sandbox)}
        <label class="field check">
          <span>MCP</span>
          <input
            type="checkbox"
            bind:checked={p.mcp}
            disabled={!state.draft.mcpServer}
            aria-label="Connect {p.name || 'profile'} to Orangery's MCP server"
          />
          {#if !state.draft.mcpServer}<span class="muted">Orangery's MCP server is off (General)</span>{/if}
          <Info label="About MCP for this agent">
            Lets it read what you selected in the preview and show you files, through Orangery's MCP server (127.0.0.1,
            a token per tab).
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
            <dd>
              signed on this computer as
              {#each run.sandbox.aws.profiles as a, j (a.profile)}{j ? ", " : ""}<code>{a.profile}</code>
                ({a.region}{a.profile === run.sandbox.aws.default && run.sandbox.aws.profiles.length > 1
                  ? ", default"
                  : ""}){/each}
            </dd>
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

<style>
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
  .actions {
    display: flex;
    gap: 2px;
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
</style>

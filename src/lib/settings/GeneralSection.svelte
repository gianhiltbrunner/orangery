<script lang="ts">
  import Info from "../Info.svelte";
  import type { Settings } from "../settings.svelte";
  import type { SettingsDialogState } from "./dialog-state.svelte";

  let { state, settings }: { state: SettingsDialogState; settings: Settings } = $props();
</script>

<h3>General</h3>
<label class="row">
  <span>Open on start</span>
  <select bind:value={state.draft.startup}>
    <option value={null}>Nothing</option>
    {#each state.draft.profiles.filter((p) => p.enabled) as p (p.id)}
      <option value={p.id}>{p.name || "(unnamed)"}</option>
    {/each}
  </select>
</label>
<label class="row check">
  <input type="checkbox" bind:checked={state.draft.reopenLastFolder} />
  <span>Reopen the last folder on launch</span>
</label>
<label class="row check">
  <input type="checkbox" bind:checked={state.draft.mcpServer} />
  <span>Orangery's MCP server</span>
  {#if settings.mcpRunning !== state.draft.mcpServer}<span class="muted">applies after a restart</span>{/if}
  <Info label="About Orangery's MCP server">
    Lets agents read what you selected in the preview and show you files, on 127.0.0.1 with a token per tab. It also
    brings <code>$EDITOR</code> and the <code>orangery</code> command into sandboxes, and AWS for them. Off: none of it,
    here or in any sandbox (for policies that allow local MCP servers only in a sandbox). For other agents on this
    computer, point their MCP settings at <code>$ORANGERY_MCP_URL</code> with the header
    <code>Authorization: Bearer $ORANGERY_MCP_TOKEN</code>, or pass the config file
    <code>$ORANGERY_MCP_CONFIG</code>; every session has these variables.
  </Info>
</label>

<h3 class="sub">Notifications</h3>
<label class="row check">
  <input type="checkbox" bind:checked={state.draft.notifications} />
  <span>Notify me when a session I can't see needs me</span>
  <Info label="About notifications">
    Orangery understands the signals agents send: terminal notifications (OSC 9, 777 and 99), the bell, and progress
    reports (OSC 9;4). For programs that send none, a long burst of output followed by silence counts too. In Claude
    Code, set <code>/config</code> → Notifications to “iTerm2” or “Terminal bell” so its questions reach you.
  </Info>
</label>

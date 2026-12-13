<script lang="ts">
  import { onMount, untrack } from "svelte";
  import { newId, type Profile, type Settings } from "./settings.svelte";

  let { settings, onclose }: { settings: Settings; onclose: () => void } = $props();

  // Edit a copy taken on open; nothing changes until Save.
  let profiles = $state<Profile[]>(untrack(() => structuredClone($state.snapshot(settings.profiles))));
  let startup = $state<string | null>(untrack(() => settings.startup));
  let error = $state<string | null>(null);
  let saving = $state(false);
  let dialog: HTMLDialogElement;

  const invalid = $derived(profiles.some((p) => !p.name.trim()));

  function add() {
    profiles.push({ id: newId(), name: "", command: "" });
  }

  function remove(i: number) {
    const [p] = profiles.splice(i, 1);
    if (startup === p.id) startup = null;
  }

  function move(i: number, dir: number) {
    const j = i + dir;
    if (j < 0 || j >= profiles.length) return;
    [profiles[i], profiles[j]] = [profiles[j], profiles[i]];
  }

  async function save() {
    saving = true;
    try {
      await settings.save({
        profiles: profiles.map((p) => ({ ...p, name: p.name.trim(), command: p.command.trim() })),
        startup,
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

<dialog bind:this={dialog} oncancel={(e) => (e.preventDefault(), onclose())}>
  <form method="dialog" onsubmit={(e) => (e.preventDefault(), save())}>
    <h2>Session profiles</h2>
    <p class="help">
      Each profile opens a terminal tab and types its command into your login shell, so your PATH
      applies and you land back in the shell when it exits. Leave the command empty for a plain
      shell. The first profile opens with ⌘T / Ctrl+Shift+T.
    </p>

    <div class="grid">
      <span class="head">Name</span>
      <span class="head">Command</span>
      <span></span>
      {#each profiles as p, i (p.id)}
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
        <span class="actions">
          <button type="button" title="Move up" disabled={i === 0} onclick={() => move(i, -1)}>↑</button>
          <button type="button" title="Move down" disabled={i === profiles.length - 1} onclick={() => move(i, 1)}>↓</button>
          <button type="button" title="Remove" onclick={() => remove(i)}>×</button>
        </span>
      {/each}
    </div>
    <button type="button" class="add" onclick={add}>+ Add profile</button>

    <label class="startup">
      Open on start
      <select bind:value={startup}>
        <option value={null}>Nothing</option>
        {#each profiles as p (p.id)}
          <option value={p.id}>{p.name || "(unnamed)"}</option>
        {/each}
      </select>
    </label>

    {#if error}<p class="error">{error}</p>{/if}

    <footer>
      <button type="button" onclick={onclose}>Cancel</button>
      <button type="submit" class="primary" disabled={invalid || saving}>Save</button>
    </footer>
  </form>
</dialog>

<style>
  dialog {
    width: min(640px, calc(100vw - 32px));
    padding: 0;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--bg);
    color: var(--fg);
    box-shadow: 0 12px 40px rgba(0, 0, 0, 0.35);
  }
  dialog::backdrop {
    background: rgba(0, 0, 0, 0.35);
  }
  form {
    padding: 16px 20px;
  }
  h2 {
    margin: 0 0 4px;
    font-size: 15px;
  }
  .help {
    margin: 0 0 14px;
    color: var(--muted);
    line-height: 1.45;
  }
  .grid {
    display: grid;
    grid-template-columns: 140px 1fr auto;
    gap: 6px 8px;
    align-items: center;
  }
  .head {
    color: var(--muted);
    font-size: 12px;
  }
  input,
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
    font-family: Menlo, "SF Mono", Consolas, monospace;
    font-size: 12px;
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
    padding: 3px 8px;
  }
  button:disabled {
    opacity: 0.4;
  }
  .actions button {
    width: 26px;
    padding: 3px 0;
  }
  .add {
    margin-top: 8px;
  }
  .startup {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 16px;
  }
  .error {
    color: #f85149;
  }
  footer {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 18px;
  }
  .primary {
    background: var(--link);
    border-color: var(--link);
    color: white;
  }
</style>

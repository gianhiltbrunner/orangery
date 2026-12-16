<script lang="ts">
  import { onMount, untrack } from "svelte";
  import { appearance } from "./theme.svelte";
  import type { Settings } from "./settings.svelte";
  import { SECTIONS, SettingsDialogState, type Section } from "./settings/dialog-state.svelte";
  import AppearanceSection from "./settings/AppearanceSection.svelte";
  import GeneralSection from "./settings/GeneralSection.svelte";
  import ProfilesSection from "./settings/ProfilesSection.svelte";
  import SandboxSection from "./settings/SandboxSection.svelte";
  import ShortcutsSection from "./settings/ShortcutsSection.svelte";

  let {
    settings,
    initial = "general",
    onclose,
  }: {
    settings: Settings;
    initial?: Section;
    onclose: () => void;
  } = $props();

  // Edit a copy taken on open; nothing is saved until Save.
  const state = untrack(() => new SettingsDialogState(settings, initial));
  let dialog: HTMLDialogElement;

  // What the shown section reads from the host (login, AWS profiles, sbx), once.
  $effect(() => {
    void [state.section, state.claudeLogin, state.awsList, state.sbx];
    untrack(() => state.loadForSection());
  });

  // `orangery settings/profile` (often an agent) changed the file while the dialog is open.
  $effect(() => {
    const saved = settings.snapshot();
    untrack(() => state.rebase(saved));
  });

  // A disabled profile can't open on start.
  $effect(() => state.dropDisabledStartup());

  // Preview theme and font live; Cancel restores the saved ones.
  $effect(() => appearance.set(state.draft.theme));
  $effect(() => appearance.setFont(state.draft.uiFont));
  $effect(() => appearance.setScale(state.draft.uiScale));

  function cancel() {
    appearance.set(settings.theme);
    appearance.setFont(settings.uiFont);
    appearance.setScale(settings.uiScale);
    onclose();
  }

  async function save() {
    if (await state.save()) onclose();
  }

  onMount(() => dialog.showModal());
</script>

<dialog bind:this={dialog} oncancel={(e) => (e.preventDefault(), cancel())} aria-label="Settings">
  <form method="dialog" onsubmit={(e) => (e.preventDefault(), save())}>
    <nav>
      <h2>Settings</h2>
      {#each SECTIONS as s (s.id)}
        <button type="button" class:on={state.section === s.id} onclick={() => (state.section = s.id)}>
          {s.label}
        </button>
      {/each}
    </nav>

    <div class="body">
      <div class="content">
        {#if state.section === "general"}
          <GeneralSection {state} {settings} />
        {:else if state.section === "sessions"}
          <ProfilesSection {state} />
        {:else if state.section === "sandbox"}
          <SandboxSection {state} />
        {:else if state.section === "shortcuts"}
          <ShortcutsSection />
        {:else}
          <AppearanceSection {state} />
        {/if}
      </div>

      {#if state.error}<p class="error">{state.error}</p>{/if}

      <footer>
        <button type="button" onclick={cancel}>Cancel</button>
        <button type="submit" class="primary" disabled={state.invalid || state.saving}>Save</button>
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
  /* Shared by the sections (settings/*.svelte), inside this dialog only. */
  dialog :global {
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
    .row.check > span {
      width: auto;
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
    .field > span:first-child {
      color: var(--muted);
    }
    .small {
      margin: -2px 0 2px 118px;
      font-size: calc(12px * var(--ui-scale));
    }
    .error {
      color: var(--git-deleted);
    }
    .muted {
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
    .muted {
      color: var(--muted);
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
  }
</style>

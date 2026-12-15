<script lang="ts">
  import Info from "../Info.svelte";
  import { FONT_SIZE, type UiFont } from "../settings.svelte";
  import { THEMES, themeById } from "../themes";
  import type { SettingsDialogState } from "./dialog-state.svelte";

  let { state }: { state: SettingsDialogState } = $props();

  const FONTS: { id: UiFont; label: string }[] = [
    { id: "geist", label: "Geist" },
    { id: "system", label: "System" },
    { id: "mono", label: "JetBrains Mono" },
  ];
  const SCALES = [80, 90, 100, 110, 120, 130, 140, 150];
</script>

<h3>Appearance</h3>
<div class="row top">
  <span>Theme</span>
  <div class="themes" role="radiogroup" aria-label="Theme">
    <button
      type="button"
      role="radio"
      aria-checked={state.draft.theme === "system"}
      class:on={state.draft.theme === "system"}
      onclick={() => (state.draft.theme = "system")}
    >
      <span class="swatch system">
        <span style:background={themeById("light")!.vars.bg}></span><span style:background={themeById("dark")!.vars.bg}
        ></span>
      </span>
      System
    </button>
    {#each THEMES as t (t.id)}
      <button
        type="button"
        role="radio"
        aria-checked={state.draft.theme === t.id}
        class:on={state.draft.theme === t.id}
        onclick={() => (state.draft.theme = t.id)}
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
        aria-checked={state.draft.uiFont === f.id}
        class:on={state.draft.uiFont === f.id}
        onclick={() => (state.draft.uiFont = f.id)}
      >
        {f.label}
      </button>
    {/each}
  </div>
</div>
<label class="row check">
  <input type="checkbox" bind:checked={state.draft.editorVim} />
  <span>Vim keys</span>
  <Info label="About vim keys">
    In the editor (<code>:w</code> saves, <code>:q</code> closes the file) and the preview (<code>i</code>
    edits, <code>j</code>/<code>k</code>, <code>gg</code>/<code>G</code>). All shortcuts are under Shortcuts.
  </Info>
</label>
<label class="row">
  <span>Interface text size</span>
  <select bind:value={state.draft.uiScale}>
    {#each SCALES as s (s)}<option value={s}>{s}%</option>{/each}
  </select>
</label>
<label class="row">
  <span>Terminal font size</span>
  <input type="number" class="num" min={FONT_SIZE.min} max={FONT_SIZE.max} bind:value={state.draft.terminalFontSize} />
  <span class="muted">px</span>
</label>

<style>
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
  .num {
    width: 64px;
  }
</style>

<script lang="ts">
  import { convertFileSrc } from "@tauri-apps/api/core";

  let { path, version }: { path: string; version: number } = $props();

  let actual = $state(false);
  let failed = $state(false);
  const src = $derived(`${convertFileSrc(path)}?v=${version}`);

  $effect(() => {
    src;
    failed = false;
  });
</script>

{#if failed}
  <p class="note">Could not load image.</p>
{:else}
  <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
  <div class="stage" class:actual>
    <img {src} alt="" onclick={() => (actual = !actual)} onerror={() => (failed = true)} />
  </div>
{/if}

<style>
  .stage {
    display: grid;
    place-items: center;
    min-height: 100%;
    padding: 16px;
    box-sizing: border-box;
  }
  img {
    max-width: 100%;
    max-height: calc(100vh - 120px);
    cursor: zoom-in;
    background: repeating-conic-gradient(var(--panel) 0 25%, transparent 0 50%) 0 0 / 16px 16px;
  }
  .actual {
    place-items: start;
  }
  .actual img {
    max-width: none;
    max-height: none;
    cursor: zoom-out;
  }
  .note {
    margin: 16px;
    color: var(--muted);
  }
</style>

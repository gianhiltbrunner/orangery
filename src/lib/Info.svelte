<!--
  An (i) that explains a setting on hover or keyboard focus, so the settings
  themselves stay short. The text stays in the DOM (screen readers get it
  through aria-describedby); it's placed with fixed coordinates so the
  dialog's scrolling never clips it.
-->
<script lang="ts">
  import type { Snippet } from "svelte";

  let { label, children }: { label: string; children: Snippet } = $props();

  const id = `info-${Math.random().toString(36).slice(2, 10)}`;
  let button = $state<HTMLButtonElement>();
  let open = $state(false);
  let pos = $state({ left: 0, top: 0 });
  const WIDTH = 340;

  function show() {
    const r = button?.getBoundingClientRect();
    if (r) {
      const left = Math.min(Math.max(8, r.left - 12), window.innerWidth - WIDTH - 8);
      // Below the icon, or above it near the bottom of the window.
      const below = r.bottom + 6;
      pos = { left, top: below + 160 > window.innerHeight ? Math.max(8, r.top - 6 - 160) : below };
    }
    open = true;
  }
</script>

<span class="info">
  <button
    type="button"
    bind:this={button}
    aria-label={label}
    aria-describedby={id}
    onmouseenter={show}
    onmouseleave={() => (open = false)}
    onfocus={show}
    onblur={() => (open = false)}
    onclick={(e) => (e.preventDefault(), open ? (open = false) : show())}
    onkeydown={(e) => e.key === "Escape" && open && (e.stopPropagation(), (open = false))}
  >
    i
  </button>
  <span role="tooltip" {id} class:open style:left="{pos.left}px" style:top="{pos.top}px" style:max-width="{WIDTH}px">
    {@render children()}
  </span>
</span>

<style>
  .info {
    display: inline-flex;
    vertical-align: middle;
  }
  button {
    width: 16px;
    height: 16px;
    padding: 0;
    border: 1px solid var(--border);
    border-radius: 50%;
    background: none;
    color: var(--muted);
    font-family: Georgia, serif;
    font-style: italic;
    font-weight: 600;
    font-size: calc(10px * var(--ui-scale));
    line-height: 1;
    cursor: help;
    display: grid;
    place-items: center;
  }
  button:hover,
  button:focus-visible {
    color: var(--fg);
    border-color: var(--fg);
  }
  [role="tooltip"] {
    display: none;
    position: fixed;
    z-index: 100;
    padding: 8px 10px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--panel);
    color: var(--fg);
    box-shadow: 0 6px 20px rgba(0, 0, 0, 0.25);
    font-size: calc(12px * var(--ui-scale));
    font-weight: normal;
    line-height: 1.45;
    white-space: normal;
    text-align: left;
  }
  [role="tooltip"].open {
    display: block;
  }
</style>

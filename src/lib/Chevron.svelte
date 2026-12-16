<script lang="ts">
  /** The disclosure arrow for anything that expands (tree folders, collapsible sections): points right, down when
   *  `open`. In a `<details>`, leave `open` out and turn `.chevron` from `details[open] > summary` in CSS. */
  let { open = false, size = 14 }: { open?: boolean; size?: number } = $props();
</script>

<svg class="chevron" class:open width={size} height={size} viewBox="0 0 16 16" aria-hidden="true">
  <path
    d="M6 4l4 4-4 4"
    fill="none"
    stroke="currentColor"
    stroke-width="1.6"
    stroke-linecap="round"
    stroke-linejoin="round"
  />
</svg>

<style>
  .chevron {
    flex: none;
    transition: transform 0.1s ease;
  }
  .chevron.open {
    transform: rotate(90deg);
  }
</style>

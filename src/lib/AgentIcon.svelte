<script lang="ts">
  import { ICONS, iconFor } from "./agent-icons";

  let { profile, size = 14 }: { profile: { command: string }; size?: number } = $props();

  const icon = $derived(ICONS[iconFor(profile)]);
</script>

<svg
  class="agent-icon"
  width={size}
  height={size}
  viewBox="0 0 24 24"
  role="img"
  aria-label={icon.title}
  style:color={icon.color}
>
  <title>{icon.title}</title>
  <path d={icon.path} fill="currentColor" fill-rule="evenodd" />
</svg>

<style>
  .agent-icon {
    flex: none;
  }
</style>

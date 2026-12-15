<script lang="ts">
  // Passes Terminal's props one by one, like Sessions does, so changing one
  // doesn't re-run effects that read another (testing-library's rerender
  // swaps the whole props object at once).
  import Terminal from "../lib/Terminal.svelte";
  import type { TerminalColors } from "../lib/themes";

  type Props = { active: boolean; theme: TerminalColors; fontSize: number };
  let { initial }: { initial: Props } = $props();
  // svelte-ignore state_referenced_locally
  const p = $state({ ...initial });

  // Assigning property by property gives each prop its own signal.
  export function set(next: Partial<Props>) {
    Object.assign(p, next);
  }
</script>

<Terminal
  active={p.active}
  theme={p.theme}
  fontSize={p.fontSize}
  session={1}
  tabId="00000000-0000-4000-8000-000000000001"
  cwd="/r"
/>

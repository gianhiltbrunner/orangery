<script lang="ts" module>
  /** Live props of each mounted stubbed preview view, by view name. */
  export const views = new Map<string, Record<string, unknown>>();
</script>

<script lang="ts">
  import { untrack } from "svelte";
  // Stands in for the preview views (CodeView, PdfView, ...) in component tests.
  // `view` names the view it replaces; see stubView() in src/test/stubs.ts.
  const props: Record<string, unknown> = $props();
  const view = untrack(() => props.view as string);

  $effect(() => {
    views.set(view, props);
    return () => views.delete(view);
  });
</script>

<div data-testid="view" data-view={view}></div>

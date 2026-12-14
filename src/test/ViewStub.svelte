<script lang="ts" module>
  /** Live props of each mounted stubbed preview view, by view name. */
  export const views = new Map<string, Record<string, unknown>>();
  /** Calls of the editor's exported methods (undo, redo), in order. */
  export const viewCalls: string[] = [];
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

  // EditView's exported methods.
  export const undo = () => viewCalls.push(`${view}:undo`);
  export const redo = () => viewCalls.push(`${view}:redo`);
</script>

<div data-testid="view" data-view={view}></div>

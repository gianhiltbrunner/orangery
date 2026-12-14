<script lang="ts">
  import { untrack } from "svelte";
  import type { EditorView } from "@codemirror/view";

  /** `text` is the initial content; remount (e.g. `{#key}`) to load new text.
   *  Saving and Esc are handled by the parent (Preview). */
  import type { EditorActions } from "../codemirror";

  let {
    text,
    path = "",
    vim = false,
    actions,
    onchange,
  }: {
    text: string;
    /** Picks the syntax highlighting. */
    path?: string;
    /** Vim keys; `:w` / `:q` call `actions`. */
    vim?: boolean;
    actions?: EditorActions;
    onchange: (text: string) => void;
  } = $props();

  let host: HTMLDivElement;
  let error = $state<string | null>(null);

  $effect(() => {
    const initial = untrack(() => text);
    let view: EditorView | undefined;
    let gone = false;
    // CodeMirror loads with the first edit, not at startup.
    import("../codemirror").then(
      (m) => {
        if (gone) return;
        view = m.createEditor(
          host,
          initial,
          (t) => onchange(t),
          untrack(() => path),
          untrack(() => ({ vim, actions })),
        );
        view.focus();
      },
      (e) => (error = String(e)),
    );
    return () => {
      gone = true;
      view?.destroy();
    };
  });
</script>

{#if error}
  <p class="note">Could not load the editor: {error}</p>
{/if}
<div class="editor" bind:this={host}></div>

<style>
  .editor {
    height: 100%;
  }
  .note {
    margin: 16px;
    color: var(--muted);
  }
</style>

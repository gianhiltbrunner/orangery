<script lang="ts">
  import { fileDiff, type DiffLine, type FileDiff } from "../ipc";
  import { git } from "../git-status.svelte";
  import { relativeTo } from "../paths";

  /** Rows rendered at most; a whole new 2 MB file would be tens of thousands. */
  const MAX_ROWS = 5000;

  let { root, path, version }: { root: string; path: string; version: number } = $props();

  let diff = $state<FileDiff | null>(null);
  let error = $state<string | null>(null);
  let shownPath = "";

  // Reload when the file changes on disk or git status changes (a commit).
  // The old diff stays until the new one arrives, so scroll position is kept.
  $effect(() => {
    const p = path;
    version;
    git.tick;
    if (p !== shownPath) {
      shownPath = p;
      diff = null;
      error = null;
    }
    let stale = false;
    fileDiff(p).then(
      (d) => {
        if (stale) return;
        diff = d;
        error = null;
      },
      (e) => !stale && (error = String(e)),
    );
    return () => (stale = true);
  });

  // Hunks cut down to MAX_ROWS lines in total.
  const shown = $derived.by(() => {
    let budget = MAX_ROWS;
    const hunks = [];
    for (const h of diff?.hunks ?? []) {
      if (budget <= 0) break;
      hunks.push({ ...h, lines: h.lines.slice(0, budget) });
      budget -= h.lines.length;
    }
    return { hunks, hidden: budget < 0 ? -budget : 0 };
  });

  const sign = (l: DiffLine) => (l.kind === "added" ? "+" : l.kind === "removed" ? "-" : " ");
</script>

{#if error}
  <p class="note">{error}</p>
{:else if diff}
  {#if !diff.status}
    <p class="note">No uncommitted changes.</p>
  {:else}
    <div class="summary">
      <span class="status {diff.status}">{diff.status}</span>
      {#if diff.oldPath}<span>from {relativeTo(root, diff.oldPath)}</span>{/if}
      {#if !diff.binary && !diff.tooLarge}
        <span class="added">+{diff.added}</span>
        <span class="removed">−{diff.removed}</span>
      {/if}
    </div>
    {#if diff.binary}
      <p class="note">Binary file, not diffed.</p>
    {:else if diff.tooLarge}
      <p class="note">File too large to diff (over 2 MB).</p>
    {:else if diff.hunks.length === 0}
      <p class="note">No line changes.</p>
    {:else}
      <table class="diff">
        {#each shown.hunks as h (h.oldStart + ":" + h.newStart)}
          <tbody>
            <tr class="hunk">
              <td class="num"></td>
              <td class="num"></td>
              <td class="text">@@ -{h.oldStart},{h.oldLines} +{h.newStart},{h.newLines} @@</td>
            </tr>
            {#each h.lines as l, i (i)}
              <tr class={l.kind}>
                <td class="num">{l.old ?? ""}</td>
                <td class="num">{l.new ?? ""}</td>
                <td class="text">{sign(l)} {l.text}</td>
              </tr>
            {/each}
          </tbody>
        {/each}
      </table>
      {#if shown.hidden}
        <p class="note">{shown.hidden} more lines not shown.</p>
      {/if}
    {/if}
  {/if}
{/if}

<style>
  .note {
    margin: 16px;
    color: var(--muted);
  }
  .summary {
    display: flex;
    gap: 10px;
    padding: 8px 16px;
    color: var(--muted);
    border-bottom: 1px solid var(--border);
  }
  .status {
    text-transform: capitalize;
  }
  .added {
    color: var(--git-added);
  }
  .removed {
    color: var(--git-deleted);
  }
  .diff {
    border-collapse: collapse;
    min-width: 100%;
    font:
      calc(12.5px * var(--ui-scale))/1.5 Menlo,
      "SF Mono",
      Consolas,
      "DejaVu Sans Mono",
      monospace;
    tab-size: 4;
  }
  td {
    padding: 0;
    vertical-align: top;
  }
  .num {
    width: 1%;
    padding: 0 8px;
    text-align: right;
    color: var(--muted);
    user-select: none;
    white-space: nowrap;
  }
  .text {
    padding: 0 16px 0 4px;
    white-space: pre;
  }
  .hunk td {
    padding-top: 4px;
    padding-bottom: 4px;
    color: var(--muted);
    background: var(--panel);
  }
  tr.added {
    background: var(--diff-added-bg);
  }
  tr.removed {
    background: var(--diff-removed-bg);
  }
</style>

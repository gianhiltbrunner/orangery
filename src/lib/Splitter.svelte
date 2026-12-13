<script lang="ts">
  // Drag handle that reports the pointer delta along one axis.
  let {
    axis,
    ondrag,
    ondone,
  }: { axis: "x" | "y"; ondrag: (delta: number) => void; ondone?: () => void } = $props();

  let last = 0;

  function down(e: PointerEvent) {
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    last = axis === "x" ? e.clientX : e.clientY;
  }

  function move(e: PointerEvent) {
    if (!(e.currentTarget as HTMLElement).hasPointerCapture(e.pointerId)) return;
    const pos = axis === "x" ? e.clientX : e.clientY;
    ondrag(pos - last);
    last = pos;
  }

  function up(e: PointerEvent) {
    (e.currentTarget as HTMLElement).releasePointerCapture(e.pointerId);
    ondone?.();
  }
</script>

<div
  class="splitter {axis}"
  role="separator"
  aria-orientation={axis === "x" ? "vertical" : "horizontal"}
  onpointerdown={down}
  onpointermove={move}
  onpointerup={up}
></div>

<style>
  .splitter {
    background: var(--border);
    flex: none;
    touch-action: none;
  }
  .x {
    width: 1px;
    cursor: col-resize;
    padding: 0 2px;
    margin: 0 -2px;
    background-clip: content-box;
    z-index: 1;
  }
  .y {
    height: 1px;
    cursor: row-resize;
    padding: 2px 0;
    margin: -2px 0;
    background-clip: content-box;
    z-index: 1;
  }
</style>

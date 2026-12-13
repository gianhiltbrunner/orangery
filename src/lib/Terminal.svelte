<script lang="ts">
  import { onMount } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { Terminal } from "@xterm/xterm";
  import { FitAddon } from "@xterm/addon-fit";
  import { WebglAddon } from "@xterm/addon-webgl";
  import "@xterm/xterm/css/xterm.css";
  import { ptyKill, ptyResize, ptySpawn, ptyWrite } from "./ipc";

  let host: HTMLDivElement;

  const dark = {
    background: "#1e1e1e",
    foreground: "#d4d4d4",
    cursor: "#d4d4d4",
    selectionBackground: "#264f78",
  };
  const light = {
    background: "#ffffff",
    foreground: "#1f2328",
    cursor: "#1f2328",
    selectionBackground: "#add6ff",
  };

  onMount(() => {
    const scheme = matchMedia("(prefers-color-scheme: dark)");
    const term = new Terminal({
      fontFamily: 'Menlo, "SF Mono", Consolas, "DejaVu Sans Mono", monospace',
      fontSize: 13,
      cursorBlink: true,
      allowProposedApi: true,
      scrollback: 10_000,
      macOptionIsMeta: true,
      theme: scheme.matches ? dark : light,
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(host);

    try {
      const webgl = new WebglAddon();
      webgl.onContextLoss(() => webgl.dispose());
      term.loadAddon(webgl);
    } catch {
      // WebGL unavailable: xterm keeps its DOM renderer.
    }

    fit.fit();

    let id: number | null = null;
    let disposed = false;

    const onScheme = () => (term.options.theme = scheme.matches ? dark : light);
    scheme.addEventListener("change", onScheme);

    ptySpawn(term.cols, term.rows, (bytes) => term.write(bytes)).then(
      (ptyId) => {
        if (disposed) return void ptyKill(ptyId);
        id = ptyId;
        // Catch up if the size changed while spawning.
        ptyResize(ptyId, term.cols, term.rows);
      },
      (e) => term.write(`\x1b[31mFailed to start shell: ${e}\x1b[0m\r\n`),
    );

    const unlistenExit = listen<number>("pty-exit", (e) => {
      if (e.payload === id) term.write("\r\n\x1b[2m[process exited]\x1b[0m\r\n");
    });

    term.onData((data) => id !== null && ptyWrite(id, data));
    term.onResize(({ cols, rows }) => id !== null && ptyResize(id, cols, rows));

    let frame = 0;
    const observer = new ResizeObserver(() => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => fit.fit());
    });
    observer.observe(host);
    term.focus();

    return () => {
      disposed = true;
      observer.disconnect();
      scheme.removeEventListener("change", onScheme);
      unlistenExit.then((f) => f());
      if (id !== null) ptyKill(id);
      term.dispose();
    };
  });
</script>

<div class="terminal" bind:this={host}></div>

<style>
  .terminal {
    width: 100%;
    height: 100%;
    padding: 4px 0 0 8px;
    box-sizing: border-box;
    background: var(--term-bg);
  }
</style>

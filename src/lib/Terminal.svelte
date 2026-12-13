<script lang="ts">
  import { onMount } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { Terminal } from "@xterm/xterm";
  import { FitAddon } from "@xterm/addon-fit";
  import { WebglAddon } from "@xterm/addon-webgl";
  import "@xterm/xterm/css/xterm.css";
  import { ptyKill, ptyResize, ptySpawn, ptyWrite } from "./ipc";

  let {
    active,
    command = null,
    isShortcut = () => false,
    onoutput,
    onbell,
    ontitle,
    onexit,
  }: {
    active: boolean;
    /** Typed into the shell once it starts, e.g. "claude". */
    command?: string | null;
    /** Key combos the app handles; xterm ignores them. */
    isShortcut?: (e: KeyboardEvent) => boolean;
    onoutput?: () => void;
    onbell?: () => void;
    ontitle?: (title: string) => void;
    onexit?: () => void;
  } = $props();

  let host: HTMLDivElement;
  let term: Terminal | null = null;
  let fit: FitAddon | null = null;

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

  // Hidden tabs keep their size, but refit and focus when shown.
  $effect(() => {
    if (active && term && fit) {
      fit.fit();
      term.focus();
    }
  });

  onMount(() => {
    const scheme = matchMedia("(prefers-color-scheme: dark)");
    const t = new Terminal({
      fontFamily: 'Menlo, "SF Mono", Consolas, "DejaVu Sans Mono", monospace',
      fontSize: 13,
      cursorBlink: true,
      allowProposedApi: true,
      scrollback: 10_000,
      macOptionIsMeta: true,
      theme: scheme.matches ? dark : light,
    });
    const f = new FitAddon();
    t.loadAddon(f);
    t.open(host);
    t.attachCustomKeyEventHandler((e) => !isShortcut(e));

    try {
      const webgl = new WebglAddon();
      webgl.onContextLoss(() => webgl.dispose());
      t.loadAddon(webgl);
    } catch {
      // WebGL unavailable: xterm keeps its DOM renderer.
    }

    f.fit();
    term = t;
    fit = f;

    let id: number | null = null;
    let disposed = false;

    const onScheme = () => (t.options.theme = scheme.matches ? dark : light);
    scheme.addEventListener("change", onScheme);

    ptySpawn(t.cols, t.rows, (bytes) => {
      t.write(bytes);
      onoutput?.();
    }).then(
      (ptyId) => {
        if (disposed) return void ptyKill(ptyId);
        id = ptyId;
        // Catch up if the size changed while spawning.
        ptyResize(ptyId, t.cols, t.rows);
        // The PTY buffers this until the shell reads its first line.
        if (command) ptyWrite(ptyId, `${command}\r`);
      },
      (e) => t.write(`\x1b[31mFailed to start shell: ${e}\x1b[0m\r\n`),
    );

    const unlistenExit = listen<number>("pty-exit", (e) => {
      if (e.payload !== id) return;
      t.write("\r\n\x1b[2m[process exited]\x1b[0m\r\n");
      onexit?.();
    });

    t.onData((data) => id !== null && ptyWrite(id, data));
    t.onResize(({ cols, rows }) => id !== null && ptyResize(id, cols, rows));
    t.onBell(() => onbell?.());
    t.onTitleChange((title) => ontitle?.(title));

    let frame = 0;
    const observer = new ResizeObserver(() => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => host.clientWidth > 0 && f.fit());
    });
    observer.observe(host);
    if (active) t.focus();

    return () => {
      disposed = true;
      observer.disconnect();
      scheme.removeEventListener("change", onScheme);
      unlistenExit.then((u) => u());
      if (id !== null) ptyKill(id);
      t.dispose();
      term = fit = null;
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

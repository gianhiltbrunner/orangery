<script lang="ts">
  import { onMount } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { Terminal } from "@xterm/xterm";
  import { FitAddon } from "@xterm/addon-fit";
  import { WebglAddon } from "@xterm/addon-webgl";
  import "@xterm/xterm/css/xterm.css";
  import { ptyKill, ptyResize, ptySpawn, ptyWrite } from "./ipc";
  import { parseOsc777, parseOsc9, parseOsc99, type Signal } from "./osc";
  import { mark, outputTaps, perfOn, terminals as perfTerminals } from "./perf";

  let {
    active,
    dark,
    fontSize,
    session,
    cwd,
    command = null,
    isShortcut = () => false,
    onoutput,
    onsignal,
    ontitle,
    onexit,
  }: {
    active: boolean;
    dark: boolean;
    fontSize: number;
    /** Session key, so agent tool calls map back to this tab. */
    session: number;
    /** Folder to start in; null = home. */
    cwd: string | null;
    /** Typed into the shell once it starts, e.g. "claude". */
    command?: string | null;
    /** Key combos the app handles; xterm ignores them. */
    isShortcut?: (e: KeyboardEvent) => boolean;
    onoutput?: () => void;
    /** Bell, agent notifications and progress reports. */
    onsignal?: (signal: Signal) => void;
    ontitle?: (title: string) => void;
    onexit?: () => void;
  } = $props();

  let host: HTMLDivElement;
  let term: Terminal | null = null;
  let fit: FitAddon | null = null;
  let ptyId: number | null = null;

  /** Types `text` at the prompt (no Enter) and focuses the terminal. */
  export function type(text: string) {
    if (ptyId === null) return false;
    ptyWrite(ptyId, text);
    term?.focus();
    return true;
  }

  const FONT = '"JetBrains Mono Variable", Menlo, Consolas, "DejaVu Sans Mono", monospace';

  const darkTheme = {
    background: "#1e1e1e",
    foreground: "#d4d4d4",
    cursor: "#d4d4d4",
    selectionBackground: "#264f78",
  };
  const lightTheme = {
    background: "#ffffff",
    foreground: "#1f2328",
    cursor: "#1f2328",
    selectionBackground: "#add6ff",
  };

  $effect(() => {
    const [d, size] = [dark, fontSize];
    if (!term || !fit) return;
    term.options.theme = d ? darkTheme : lightTheme;
    if (term.options.fontSize !== size) {
      term.options.fontSize = size;
      fit.fit();
    }
  });

  // Hidden tabs keep their size, but refit and focus when shown.
  $effect(() => {
    if (active && term && fit) {
      fit.fit();
      term.focus();
    }
  });

  // xterm measures the font when it opens, so load JetBrains Mono first or
  // the cells come out misaligned.
  onMount(() => {
    let cleanup: (() => void) | undefined;
    let gone = false;
    document.fonts
      .load(`${fontSize}px "JetBrains Mono Variable"`)
      .catch(() => {})
      .finally(() => {
        if (!gone) cleanup = start();
      });
    return () => {
      gone = true;
      cleanup?.();
    };
  });

  function start() {
    const t = new Terminal({
      fontFamily: FONT,
      fontSize,
      cursorBlink: true,
      allowProposedApi: true,
      scrollback: 10_000,
      macOptionIsMeta: true,
      theme: dark ? darkTheme : lightTheme,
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


    if (perfOn) {
      perfTerminals.set(session, { term: t, ptyId: () => id });
      mark("term_start");
    }
    ptySpawn(session, cwd, t.cols, t.rows, (bytes) => {
      t.write(bytes);
      onoutput?.();
      if (perfOn) for (const tap of outputTaps) tap(session, bytes);
    }).then(
      (spawned) => {
        if (disposed) return void ptyKill(spawned);
        id = ptyId = spawned;
        mark("pty_spawned");
        // Catch up if the size changed while spawning.
        ptyResize(spawned, t.cols, t.rows);
        // The PTY buffers this until the shell reads its first line.
        if (command) ptyWrite(spawned, `${command}\r`);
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
    t.onBell(() => onsignal?.({ kind: "notify", message: "" }));
    for (const [code, parse] of [
      [9, parseOsc9],
      [777, parseOsc777],
      [99, parseOsc99],
    ] as const) {
      t.parser.registerOscHandler(code, (data) => {
        const signal = parse(data);
        if (signal) onsignal?.(signal);
        return signal !== null;
      });
    }
    t.onTitleChange((title) => ontitle?.(title));

    let frame = 0;
    const observer = new ResizeObserver(() => {
      cancelAnimationFrame(frame);
      // Hidden or detached terminals have no size to fit to.
      frame = requestAnimationFrame(() => host?.clientWidth > 0 && f.fit());
    });
    observer.observe(host);
    if (active) t.focus();

    return () => {
      disposed = true;
      if (perfOn) perfTerminals.delete(session);
      observer.disconnect();
      cancelAnimationFrame(frame);
      unlistenExit.then((u) => u());
      if (id !== null) ptyKill(id);
      t.dispose();
      term = fit = null;
      ptyId = null;
    };
  }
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

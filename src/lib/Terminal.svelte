<script lang="ts">
  import { onMount } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { Terminal } from "@xterm/xterm";
  import { FitAddon } from "@xterm/addon-fit";
  import { WebglAddon } from "@xterm/addon-webgl";
  import { WebLinksAddon } from "@xterm/addon-web-links";
  import "@xterm/xterm/css/xterm.css";
  import { openLink, ptyKill, ptyResize, ptySpawn, ptyWrite, sandboxPrepare, webLink } from "./ipc";
  import { parseOsc777, parseOsc9, parseOsc99, type Signal } from "./osc";
  import type { TerminalColors } from "./themes";
  import { sandboxName } from "./session-store.svelte";
  import { explainSbx } from "./sbx-errors";
  import { mark, outputTaps, perfOn, terminals as perfTerminals } from "./perf";

  let {
    active,
    theme,
    fontSize,
    session,
    tabId,
    claudeSession,
    cwd,
    sandbox = null,
    command = null,
    isShortcut = () => false,
    onoutput,
    onsignal,
    ontitle,
    onexit,
  }: {
    active: boolean;
    /** Colours from the app theme. */
    theme: TerminalColors;
    fontSize: number;
    /** Session key, so agent tool calls map back to this tab. */
    session: number;
    /** `$ORANGERY_TAB_ID` in the shell; names the tab's sandbox. */
    tabId: string;
    /** `$ORANGERY_CLAUDE_SESSION`: the conversation a resume picks up (else the tab id). */
    claudeSession?: string;
    /** Run in a Docker Sandbox instead of a login shell (args already chosen for start or resume). */
    sandbox?: {
      agent: string;
      args: string[];
      allow?: string[];
      deny?: string[];
      inject?: boolean;
      mcp?: boolean;
      aws?: { profile: string; region: string } | null;
      mounts?: { path: string; write: boolean }[];
      /** When resuming: the args to start fresh with if there's nothing to resume. */
      fresh?: string[];
      /** The sandbox's name, if not the usual one for this tab (see `sandboxOf`). */
      name?: string;
      error?: string;
    } | null;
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

  $effect(() => {
    const [colors, size] = [theme, fontSize];
    if (!term || !fit) return;
    term.options.theme = { ...colors };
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

  /** Clicking a link opens it in the browser (web links only); hovering shows where it goes. */
  const links = {
    activate: (_e: MouseEvent, uri: string) => void openLink(uri).catch(() => {}),
    hover: (_e: MouseEvent, uri: string) => (host.title = webLink(uri) ? uri : ""),
    leave: () => (host.title = ""),
  };

  function start() {
    const t = new Terminal({
      fontFamily: FONT,
      fontSize,
      cursorBlink: true,
      allowProposedApi: true,
      scrollback: 10_000,
      macOptionIsMeta: true,
      theme: { ...theme },
      // Links programs print (OSC 8, e.g. Claude Code's): xterm's own handler
      // asks with confirm() and then window.open, which a Tauri window ignores.
      // Hovering shows where it goes, since a link's text needn't match its address.
      linkHandler: { ...links, allowNonHttpProtocols: false },
    });
    const f = new FitAddon();
    t.loadAddon(f);
    // Plain addresses in the output (e.g. what `gh pr create` prints).
    t.loadAddon(new WebLinksAddon(links.activate, { hover: links.hover, leave: links.leave }));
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
    if (sandbox?.error) {
      t.write(`\x1b[31mCan't start in a sandbox: ${sandbox.error}\x1b[0m\r\n`);
      return () => t.dispose();
    }
    const spec = sandbox
      ? {
          provider: "sbx" as const,
          agent: sandbox.agent,
          args: sandbox.args,
          name: sandbox.name ?? sandboxName(tabId),
          allow: sandbox.allow ?? [],
          deny: sandbox.deny ?? [],
          inject: sandbox.inject ?? false,
          mcp: sandbox.mcp ?? false,
          aws: sandbox.aws ?? null,
          mounts: sandbox.mounts ?? [],
        }
      : null;
    if (spec && !cwd) {
      t.write("\x1b[31mCan't start in a sandbox: open a folder first (the sandbox gets that folder only).\x1b[0m\r\n");
      return () => t.dispose();
    }
    // A sandbox runs no shell, so the host's `resume || fresh` is done here:
    // an agent that says right away there's nothing to resume starts fresh.
    let startedAt = 0;
    let early = "";
    let fellBack = false;
    const spawn = (s = spec) => {
      startedAt = performance.now();
      early = "";
      return ptySpawn(
        session,
        tabId,
        cwd,
        t.cols,
        t.rows,
        (bytes) => {
          t.write(bytes);
          if (early.length < 8192) early += new TextDecoder().decode(bytes);
          onoutput?.();
          if (perfOn) for (const tap of outputTaps) tap(session, bytes);
        },
        s,
        claudeSession,
      ).then(
        (spawned) => {
          if (disposed) return void ptyKill(spawned);
          id = ptyId = spawned;
          mark("pty_spawned");
          // Catch up if the size changed while spawning.
          ptyResize(spawned, t.cols, t.rows);
          // The PTY buffers this until the shell reads its first line. A
          // sandbox runs its agent itself: nothing to type.
          if (command && !spec) ptyWrite(spawned, `${command}\r`);
        },
        (e) => t.write(`\x1b[31m${spec ? `Can't start the sandbox: ${explainSbx(e)}` : `Failed to start shell: ${e}`}\x1b[0m\r\n`),
      );
    };
    /** Whether the run that just ended was a resume with nothing to resume. */
    const nothingToResume = () =>
      !!spec &&
      !!sandbox?.fresh &&
      !fellBack &&
      performance.now() - startedAt < 60_000 &&
      /no conversation found|no (previous )?(session|conversation)s? (found|to (continue|resume))/i.test(early);

    // Before attaching: the sandbox is created (with Orangery's files) and
    // gets its network rules; the terminal then attaches to it by name.
    if (spec) {
      t.write("\x1b[2mPreparing the sandbox…\x1b[0m\r\n");
      sandboxPrepare(spec, cwd!).then(
        () => {
          if (!disposed) spawn();
        },
        (e) => t.write(`\x1b[31mCan't prepare the sandbox: ${explainSbx(e)}\x1b[0m\r\n`),
      );
    } else {
      spawn();
    }

    const unlistenExit = listen<number>("pty-exit", (e) => {
      if (e.payload !== id) return;
      if (nothingToResume()) {
        fellBack = true;
        id = null;
        t.write("\r\n\x1b[2mNothing to resume in this sandbox yet: starting a new conversation.\x1b[0m\r\n");
        void spawn({ ...spec!, args: sandbox!.fresh! });
        return;
      }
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

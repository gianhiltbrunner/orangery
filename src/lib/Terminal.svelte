<script lang="ts">
  import { onMount } from "svelte";
  import type { AwsRun } from "./aws-profiles";
  import { listen } from "@tauri-apps/api/event";
  import { Terminal } from "@xterm/xterm";
  import { FitAddon } from "@xterm/addon-fit";
  import { WebglAddon } from "@xterm/addon-webgl";
  import { WebLinksAddon } from "@xterm/addon-web-links";
  import "@xterm/xterm/css/xterm.css";
  import { openLink, ptyAck, ptyKill, ptyResize, ptySpawn, ptyWrite, sandboxPrepare, webLink } from "./ipc";
  import { stripControls } from "./selection";
  import { isCopyKey, isNewlineKey } from "./shortcuts";
  import { parseOsc777, parseOsc9, parseOsc99, type Signal } from "./osc";
  import type { TerminalColors } from "./themes";
  import { sandboxName } from "./session-store.svelte";
  import { rejectedFlag } from "./agents";
  import { outputGate } from "./output-gate";
  import { DEFAULT_PROVIDER, providerOf, type ProviderId } from "./sandbox-providers";
  import { mark, outputTaps, perfOn, terminals as perfTerminals } from "./perf";

  let {
    active,
    theme,
    fontSize,
    session,
    tabId,
    legacyConversation,
    cwd,
    sandbox = null,
    command = null,
    plain = null,
    newline = null,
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
    /** A conversation id earlier versions saved for the tab (see `Session.legacyConversation`). */
    legacyConversation?: string;
    /** Run in a sandbox instead of a login shell (args already chosen for start or resume). */
    sandbox?: {
      /** Which provider runs it; missing: the default one. */
      provider?: ProviderId;
      agent: string;
      args: string[];
      allow?: string[];
      deny?: string[];
      inject?: boolean;
      mcp?: boolean;
      aws?: AwsRun | null;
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
    /** `command` without what Orangery added: run if the agent refuses one of Orangery's options. */
    plain?: string | null;
    /** What Shift+Enter sends (see `newlineFor`); null: the same as Enter. */
    newline?: { data: string; programs: string[] } | null;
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
  /** An option of Orangery's the agent refused at launch (see `checkRefused`). */
  let refused = $state<string | null>(null);
  /** How long after launch a refusal counts: later output is the agent's own. */
  const REFUSAL_WINDOW_MS = 20_000;

  /** Runs the profile's own command at the shell prompt the refusing agent left. */
  function runPlain() {
    if (ptyId === null || !plain) return;
    ptyWrite(ptyId, `${plain}\r`);
    refused = null;
    term?.focus();
  }
  /** The size changed while hidden: refit when shown. */
  let needsFit = false;
  /**
   * The GPU renderer, loaded for the active tab only: hidden tabs fall back to
   * xterm's DOM renderer, which is paused while off-screen, so they hold no
   * WebGL context (WebKit allows ~16) and redraw nothing.
   */
  let webgl: WebglAddon | null = null;
  /** The last context was lost: the next one is the retry. */
  let webglLost = false;
  /** WebGL failed for good (unavailable, or lost again on the retry): DOM renderer only. */
  let webglOff = false;

  function attachWebgl(t: Terminal) {
    if (webgl || webglOff) return;
    try {
      const addon = new WebglAddon();
      addon.onContextLoss(() => {
        if (webgl === addon) webgl = null;
        addon.dispose();
        // Lost twice in a row: stay on the DOM renderer.
        if (webglLost) webglOff = true;
        webglLost = true;
      });
      t.loadAddon(addon);
      webgl = addon;
    } catch {
      // WebGL unavailable: xterm keeps its DOM renderer.
      webglOff = true;
    }
  }

  function detachWebgl() {
    if (!webgl) return;
    const addon = webgl;
    webgl = null;
    // It lasted until hidden: a later loss gets its retry again.
    webglLost = false;
    addon.dispose();
  }

  /** Unacknowledged output above which the ack goes out right away. */
  const ACK_NOW = 256 * 1024;
  /** Otherwise acks are batched this long (ms). */
  const ACK_DELAY = 16;
  /** The pty gets the final size this long (ms) after the last change. */
  const RESIZE_DELAY = 100;

  /**
   * Types `text` at the prompt (no Enter) and focuses the terminal. Control
   * characters are dropped, and a terminal in bracketed paste mode gets it as
   * a paste, so a file name can't run commands.
   */
  export function type(text: string) {
    if (ptyId === null) return false;
    let safe = stripControls(text);
    if (term?.modes.bracketedPasteMode) {
      // Can't survive the stripping above (no ESC left), but never let the
      // payload end the paste early.
      while (safe.includes("\x1b[201~")) safe = safe.replaceAll("\x1b[201~", "");
      safe = `\x1b[200~${safe}\x1b[201~`;
    }
    ptyWrite(ptyId, safe);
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

  // Hidden tabs keep their size, but refit (if it changed) and focus when
  // shown. Only the active tab renders with WebGL; a hidden one keeps parsing
  // its output (notifications, acks) but draws nothing until shown.
  $effect(() => {
    // Read `active` first: it's what re-runs this (term isn't reactive).
    const shown = active;
    if (!term || !fit) return;
    if (shown) {
      // Output that waited while hidden is parsed now, before anything new.
      outputGate.flush(session);
      attachWebgl(term);
      if (needsFit && host?.clientWidth > 0) {
        needsFit = false;
        fit.fit();
      }
      // Draw what came in while hidden (xterm also does on becoming visible).
      term.refresh(0, term.rows - 1);
      term.focus();
    } else {
      detachWebgl();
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
      scrollback: 5_000,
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
    // Shift+Enter goes through xterm, which first sends what an input method
    // still has pending; only the Enter it then sends is replaced, in onData.
    let newlineKey = false;
    t.attachCustomKeyEventHandler((e) => {
      if (isCopyKey(e) && t.hasSelection()) {
        void navigator.clipboard.writeText(t.getSelection()).catch(() => {});
        e.preventDefault();
        return false;
      }
      newlineKey = isNewlineKey(e);
      return !isShortcut(e);
    });
    if (active) attachWebgl(t);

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
    /** The sandbox provider's errors, explained. */
    const explain = (e: unknown) => providerOf(sandbox?.provider)?.explainError(e) ?? String(e);
    const spec = sandbox
      ? {
          provider: sandbox.provider ?? DEFAULT_PROVIDER,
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

    // Flow control: each spawn is a run; the bytes xterm has parsed are acked
    // to its pty in batches. Hidden tabs ack too (xterm parses their output all
    // the same), so background agents run at full speed. A run that's over
    // (exited, replaced, unmounted) drops what it hadn't acked.
    type Run = { id: number | null; pending: number; timer?: ReturnType<typeof setTimeout> };
    let run: Run | null = null;
    const flushAck = (r: Run) => {
      clearTimeout(r.timer);
      r.timer = undefined;
      // Not spawned yet: the spawn flushes once the id is known.
      if (r !== run || r.id === null || r.pending === 0) return;
      void ptyAck(r.id, r.pending);
      r.pending = 0;
    };
    const consumed = (r: Run, bytes: number) => {
      if (r !== run) return;
      r.pending += bytes;
      if (r.pending >= ACK_NOW) flushAck(r);
      else r.timer ??= setTimeout(() => flushAck(r), ACK_DELAY);
    };
    const endRun = () => {
      if (run) clearTimeout(run.timer);
      run = null;
    };

    // Exits that come in while a spawn is pending: a process that exits at
    // once can report it before its spawn resolves.
    let spawning = false;
    const exitedEarly = new Set<number>();

    const spawn = (s = spec) => {
      startedAt = performance.now();
      early = "";
      refused = null;
      const r: Run = { id: null, pending: 0 };
      run = r;
      spawning = true;
      return ptySpawn(
        session,
        tabId,
        cwd,
        t.cols,
        t.rows,
        (bytes) => {
          const n = bytes.length;
          // Hidden tabs parse on a shared budget (see output-gate.ts); acks
          // follow parsing, so a flooding program is paced, not dropped.
          outputGate.push(session, n, active, () => {
            if (!disposed) t.write(bytes, () => consumed(r, n));
          });
          if (early.length < 8192) {
            early += new TextDecoder().decode(bytes);
            checkRefused();
          }
          onoutput?.();
          if (perfOn) for (const tap of outputTaps) tap(session, bytes);
        },
        s,
        legacyConversation,
      ).then(
        (spawned) => {
          spawning = false;
          const exited = exitedEarly.has(spawned);
          exitedEarly.clear();
          if (disposed) return void ptyKill(spawned);
          id = ptyId = r.id = spawned;
          mark("pty_spawned");
          flushAck(r);
          if (exited) return exit();
          // Catch up if the size changed while spawning.
          ptyResize(spawned, t.cols, t.rows);
          // The PTY buffers this until the shell reads its first line. A
          // sandbox runs its agent itself: nothing to type.
          if (command && !spec) ptyWrite(spawned, `${command}\r`);
        },
        (e) => {
          spawning = false;
          exitedEarly.clear();
          if (r === run) endRun();
          t.write(
            `\x1b[31m${spec ? `Can't start the sandbox: ${explain(e)}` : `Failed to start shell: ${e}`}\x1b[0m\r\n`,
          );
        },
      );
    };
    /**
     * An agent that refuses an option Orangery added (it changed, or Orangery
     * is out of date) exits right away: offer to run the profile's own command.
     */
    const checkRefused = () => {
      if (spec || !command || !plain || refused || performance.now() - startedAt > REFUSAL_WINDOW_MS) return;
      refused = rejectedFlag(early, command, plain);
    };
    /** Whether the run that just ended was a resume with nothing to resume. */
    const nothingToResume = () =>
      !!spec &&
      !!sandbox?.fresh &&
      !fellBack &&
      performance.now() - startedAt < 60_000 &&
      /no conversation found|no (previous )?(session|conversation)s? (found|to (continue|resume))/i.test(early);

    /** This terminal's pty (`id`) exited. */
    const exit = () => {
      // Everything it printed comes before the exit notice.
      outputGate.flush(session);
      endRun();
      if (nothingToResume()) {
        fellBack = true;
        // Nothing to type into until the fresh run has spawned.
        id = ptyId = null;
        t.write("\r\n\x1b[2mNothing to resume in this sandbox yet: starting a new conversation.\x1b[0m\r\n");
        void spawn({ ...spec!, args: sandbox!.fresh! });
        return;
      }
      t.write("\r\n\x1b[2m[process exited]\x1b[0m\r\n");
      onexit?.();
    };

    // Listening before spawning, so no exit is missed.
    const unlistenExit = listen<number>("pty-exit", (e) => {
      if (disposed) return;
      if (id !== null && e.payload === id) exit();
      else if (spawning) exitedEarly.add(e.payload);
    });

    unlistenExit.then(
      () => {
        if (disposed) return;
        // Before attaching: the sandbox is created (with Orangery's files) and
        // gets its network rules; the terminal then attaches to it by name.
        if (spec) {
          t.write("\x1b[2mPreparing the sandbox…\x1b[0m\r\n");
          sandboxPrepare(spec, cwd!).then(
            () => {
              if (!disposed) spawn();
            },
            (e) => t.write(`\x1b[31mCan't prepare the sandbox: ${explain(e)}\x1b[0m\r\n`),
          );
        } else {
          spawn();
        }
      },
      (e) => t.write(`\x1b[31mFailed to start shell: ${e}\x1b[0m\r\n`),
    );

    // xterm refits every frame of a drag; the pty (and the program redrawing
    // for it) gets only the final size.
    let resizeTimer: ReturnType<typeof setTimeout> | undefined;
    t.onData((data) => {
      if (id === null) return;
      if (newlineKey && data === "\r" && newline) {
        newlineKey = false;
        // Enter once the agent has ended. A sandbox runs nothing else.
        void ptyWrite(id, newline.data, spec ? undefined : { programs: newline.programs, data });
      } else void ptyWrite(id, data);
    });
    t.onResize(() => {
      clearTimeout(resizeTimer);
      resizeTimer = setTimeout(() => id !== null && ptyResize(id, t.cols, t.rows), RESIZE_DELAY);
    });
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
      frame = requestAnimationFrame(() => {
        // Hidden or detached terminals have no size to fit to.
        if (!(host?.clientWidth > 0)) return;
        // Hidden tabs refit when shown, not on every frame of a window drag.
        if (active) f.fit();
        else needsFit = true;
      });
    });
    observer.observe(host);
    if (active) t.focus();

    return () => {
      disposed = true;
      outputGate.drop(session);
      endRun();
      if (perfOn) perfTerminals.delete(session);
      observer.disconnect();
      cancelAnimationFrame(frame);
      clearTimeout(resizeTimer);
      unlistenExit.then(
        (u) => u(),
        () => {},
      );
      if (id !== null) ptyKill(id);
      detachWebgl();
      t.dispose();
      term = fit = null;
      ptyId = null;
    };
  }
</script>

<div class="wrap">
  <div class="terminal" bind:this={host}></div>
  {#if refused}
    <div class="refused" role="alert">
      <span>
        The agent refused Orangery's option <code>{refused}</code>: it may have changed, and Orangery may need an
        update.
      </span>
      <button onclick={runPlain}>Start without Orangery's options</button>
      <button class="dismiss" title="Dismiss" onclick={() => (refused = null)}>×</button>
    </div>
  {/if}
</div>

<style>
  .wrap {
    position: relative;
    width: 100%;
    height: 100%;
  }
  .refused {
    position: absolute;
    left: 8px;
    right: 14px;
    bottom: 8px;
    z-index: 2;
    display: flex;
    gap: 10px;
    align-items: center;
    padding: 6px 8px 6px 12px;
    color: var(--fg);
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: 6px;
    box-shadow: 0 4px 16px rgba(0, 0, 0, 0.15);
    font-size: calc(12px * var(--ui-scale));
  }
  .refused span {
    flex: 1;
  }
  .refused button {
    padding: 3px 10px;
    color: inherit;
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 4px;
  }
  .refused .dismiss {
    padding: 0 6px;
    border: 0;
    background: none;
    color: var(--muted);
  }
  .terminal {
    width: 100%;
    height: 100%;
    padding: 4px 0 0 8px;
    box-sizing: border-box;
    background: var(--term-bg);
  }
</style>

<script lang="ts" module>
  import type { Signal } from "../lib/osc";

  export interface StubProps {
    active: boolean;
    theme: { background: string };
    fontSize: number;
    session: number;
    tabId: string;
    cwd: string | null;
    sandbox?: { agent: string; args: string[]; error?: string } | null;
    command?: string | null;
    isShortcut?: (e: KeyboardEvent) => boolean;
    onoutput?: () => void;
    onsignal?: (signal: Signal) => void;
    ontitle?: (title: string) => void;
    onexit?: () => void;
  }

  /** Props of each mounted stub by session key; text typed into each. */
  export const mounted = new Map<number, StubProps>();
  export const typed: [number, string][] = [];
  /** Whether `type` reports success (a real terminal fails before its pty starts). */
  export const stub = { ready: true };
</script>

<script lang="ts">
  // Stands in for Terminal.svelte in component tests: no xterm, no pty.
  let props: StubProps = $props();

  $effect(() => {
    mounted.set(props.session, props);
    return () => mounted.delete(props.session);
  });

  export function type(text: string) {
    if (!stub.ready) return false;
    typed.push([props.session, text]);
    return true;
  }
</script>

<div data-testid="terminal-{props.session}" data-command={props.command ?? ""} data-active={props.active}></div>

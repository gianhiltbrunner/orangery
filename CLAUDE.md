# Pitwall

Tauri 2 desktop app: file tree + read-only preview + tabbed terminals for running coding agents (Claude Code, Codex, …) in parallel. The spec is `docs/HANDOVER.md` (see the changes note at its top) — read it before starting a new MVP step and follow its build order. Keep it vendor independent: agents are user-defined session profiles, never hard-coded.

## Layout
- `src/` — Svelte 5 + TS frontend (plain Vite, no SvelteKit). Use runes for state, no state library. Session logic lives in `lib/session-store.svelte.ts` (pure, unit-tested); keep components thin.
- `src-tauri/` — Rust core: `pty.rs` (spawn/write/resize/kill, output batched every 4 ms / 64 KB and sent raw over a `Channel<InvokeResponseBody>`), `fs.rs` (list_dir, read_text, watch), `settings.rs` (atomic JSON state files in the app config dir), `protocol.rs` (`pwfile://`, serves preview files from the open folder only, plus its repository's other git worktrees, which agents often create next to it), `mcp.rs` (minimal MCP server for agents: keep it to a few tools with short descriptions, they cost context in every conversation), `agents.rs` (per-session env vars the built-in profiles use to connect Claude Code, Codex, opencode and pi, plus the `pitwall` launcher on `PATH`), `cli.rs` (`pitwall <command>`: the same executable answers CLI calls and exits; session commands go through the MCP server with the session token, `settings`/`profile` edit settings.json and the app reloads it; its copies of theme ids and limits are checked against the frontend by `cli-sync.test.ts`). Planned: `srt.rs` (sandbox settings schema mapping, kept in one module).
- New Tauri commands must also be listed in `build.rs` and allowed in `capabilities/default.json`.

## Commands
- `npm run tauri dev` — run the app
- `npm run check` — svelte-check / TS
- `npm test` — Vitest unit tests
- `npm run coverage` — Vitest with v8 coverage and the `src/lib` thresholds (DOM tests opt in with `// @vitest-environment happy-dom`)
- `cd src-tauri && cargo test` — Rust unit tests
- Coverage (local only, not in CI): `cd src-tauri && cargo llvm-cov --summary-only` (`--html` for a report; needs `rustup component add llvm-tools-preview` and `cargo install cargo-llvm-cov`)

## CI
- CI runs on every push to main and every PR, on Linux, macOS and Windows (free, the repo is public). Still verify locally before pushing: `npm run check`, `npm test` (or `npm run coverage`), `npm run build`, `cd src-tauri && cargo test`.
- Keep perf/benchmark tests `#[ignore]`d.

## Rules
- Snappiness first: lazy-load pdf.js and Shiki grammars; initial JS < ~300 KB gzipped.
- Only permissive licenses (MIT/Apache/BSD/MPL; SIL OFL for bundled fonts: Geist and JetBrains Mono). No telemetry, no network calls.
- Pin exact dependency versions in `package.json` and `Cargo.toml`.
- Capabilities in `src-tauri/capabilities/` must allow only the commands and paths actually used.
- Spawn processes with argv arrays, never shell strings.

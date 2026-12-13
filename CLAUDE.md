# Claude Workbench

Tauri 2 desktop app: file tree + read-only preview + tabbed terminals for running coding agents (Claude Code, Codex, …) in parallel. The spec is `docs/HANDOVER.md` (see the changes note at its top) — read it before starting a new MVP step and follow its build order. Keep it vendor independent: agents are user-defined session profiles, never hard-coded.

## Layout
- `src/` — Svelte 5 + TS frontend (plain Vite, no SvelteKit). Use runes for state, no state library.
- `src-tauri/` — Rust core: `pty.rs` (spawn/write/resize/kill, output batched every 4 ms / 64 KB and sent raw over a `Channel<InvokeResponseBody>`), `fs.rs` (list_dir, read_text, watch), `settings.rs` (atomic JSON in the app config dir). Planned: `srt.rs` (sandbox settings schema mapping, kept in one module).
- New Tauri commands must also be listed in `build.rs` and allowed in `capabilities/default.json`.

## Commands
- `npm run tauri dev` — run the app
- `npm run check` — svelte-check / TS
- `cd src-tauri && cargo test` — Rust unit tests

## Rules
- Snappiness first: lazy-load pdf.js and Shiki grammars; initial JS < ~300 KB gzipped.
- Only permissive licenses (MIT/Apache/BSD/MPL). No telemetry, no network calls.
- Pin exact dependency versions in `package.json` and `Cargo.toml`.
- Capabilities in `src-tauri/capabilities/` must allow only the commands and paths actually used.
- Spawn processes with argv arrays, never shell strings.

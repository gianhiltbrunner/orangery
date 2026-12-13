# Claude Workbench

Tauri 2 desktop app: file tree + read-only preview + terminal for running Claude Code. The spec is `docs/HANDOVER.md` — read it before starting a new MVP step and follow its build order.

## Layout
- `src/` — Svelte 5 + TS frontend (plain Vite, no SvelteKit). Use runes for state, no state library.
- `src-tauri/` — Rust core. Planned modules: `pty.rs` (spawn/write/resize/kill, batched output over a `Channel<Vec<u8>>`), `fs.rs` (list_dir, read_text, watch), `srt.rs` (sandbox settings schema mapping, kept in one module).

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

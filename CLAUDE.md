# Orangery

Tauri 2 desktop app: file tree + read-only preview + tabbed terminals for running coding agents (Claude Code, Codex, …) in parallel. Keep it vendor independent: agents are user-defined session profiles, never hard-coded.

## Goals

- Snappy: cold start under 1 s, no visible typing lag, a preview within 100 ms of a click (PDFs aside), agent edits in the tree and preview within ~300 ms, 10 MB of terminal output without freezing the UI. `docs/PERFORMANCE.md` has the measurements and how to rerun them.
- Live: the tree and open preview follow changes on disk without a reload.
- Free and open: permissive licenses only, no paid services, no telemetry.
- macOS and Windows first; Linux works (WebKitGTK is slower, don't optimize for it).
- Agents do the editing; Orangery shows the results. Its own editing stays small (quick edits, Markdown task lists), no extensions or LSP.

## Layout

- `src/` — Svelte 5 + TS frontend (plain Vite, no SvelteKit). Use runes for state, no state library. Session logic lives in `lib/session-store.svelte.ts` (pure, unit-tested); keep components thin. Everything vendor-specific about agents (detecting the agent a profile runs, MCP/resume/hook flags in its launch commands) is in `lib/agents.ts`; sandbox providers (ids, error explanations, rules parsing) in `lib/sandbox-providers.ts`. Rendered Markdown can tick GFM task lists and edit a block in place (`lib/preview/md-edit.ts`: line-exact edits, saved with the version token like any edit, never over an agent's newer version). Terminal output of hidden tabs is parsed on a shared per-frame budget (`lib/output-gate.ts`), the active tab at once: the page has one JavaScript thread, and unbudgeted floods in hidden tabs froze typing in the visible one. Elsewhere, call those tables, never `id === "claude"`. The Settings dialog edits a draft; when the file changes while it's open (`orangery settings`/`profile`, often run by an agent), `lib/settings/rebase.ts` takes the outside changes into fields the user hasn't touched, so Save never writes a stale copy over them.
- `src-tauri/` — Rust core. `lib.rs` is module wiring and `run()` (setup, `pwfile://`, `generate_handler!`); `state.rs` is `AppState` (per window: open folder, watcher, selection, PTYs and their MCP tokens, `orangery edit` grants) and the confined file access every command goes through (open folder plus its repository's other work trees), plus `AppHost` (MCP events to the UI); `window.rs` is windows, the quit handshake and the macOS menu; `commands/{fs,git,pty,sandbox,settings,window}.rs` are the Tauri commands, thin over the modules below (`commands/pty.rs` composes a host session's environment in the pure `host_session_env`). Commands return `error::Error` (`error.rs`: `{ kind, message }`, kind in snake_case: `no_folder`, `not_found`, `exists`, `outside_root`, `is_directory`, `invalid`, `sandbox`, `git`, `io`, `other`; io errors map by kind, the confinement checks' own `PermissionDenied` is `outside_root`); the frontend gets them as `IpcError` (`src/lib/errors.ts`, branch with `errorKind(e)`, never on message text). `pty.rs` (spawn/write/resize/kill, a writer thread per session so `pty_write` never blocks, output batched every 8 ms / 64 KB and sent raw over a `Channel<InvokeResponseBody>`, flow control via `pty_ack`: output pauses past 2 MiB unacknowledged), `fs.rs` (list_dir, read_text, write_text, create_file, and `resolve_deletable` + `trash` for the tree's Delete: to the system Trash via the `trash` crate, never a permanent delete; the parent is canonicalized so a symlink goes as the link itself) with `fs/watch.rs` (the debounced watcher and `IgnoreStack`: git's ignore rules, `info/exclude` from the shared git dir so linked work trees and subfolder roots get it too), `git.rs` (repo paths, status, work trees, `within_repo`) with `git/shadow.rs` (the sanitized shadow git dir that keeps `git status` from running anything a repository names) and `git/diff.rs` (a file's diff), `settings.rs` (atomic JSON state files in the app config dir), `protocol.rs` (`pwfile://`, serves preview files from the open folder only, plus its repository's other git worktrees, which agents often create next to it; supports single byte `Range` requests for pdf.js), `mcp.rs` (minimal MCP server for agents: keep it to a few tools with short descriptions, they cost context in every conversation), `agents.rs` (the agent adapters, `AgentKind`: everything vendor-specific lives here and nowhere else in Rust: detection from a profile's program or its optional `agent` field, per-session env vars that connect Claude Code, Codex, opencode and pi, Claude's settings/hook file and the per-tab conversation file it writes (`claude-sessions/<tab>`, the one copy; a tab's old saved copy only seeds it), sandbox logins and MCP configs, inherited vars to strip; plus the `orangery` launcher on `PATH`), `cli/` (`orangery <command>`: the same executable answers CLI calls and exits; `cli/mod.rs` has help, `Env` and dispatch, `cli/session.rs` the session commands, which go through the MCP server with the session token, `cli/settings.rs` and `cli/profile.rs` edit settings.json and the app reloads it, `cli/sandbox.rs` the sandbox commands; `cli/settings.rs`'s copies of theme ids and limits, and agents.rs's agent and built-in profile ids, are checked against the frontend by `cli-sync.test.ts`). `sandbox/` (optional, external sandbox providers: `sandbox/mod.rs` is the generic part, routed by `Provider` from a spec's `provider` (missing = `sbx`): spec types, name/host/mount validation, the per-tab injection of `agents/orangery-sandbox.sh` as `orangery`/`$EDITOR` plus the agents' MCP configs, which the MCP server switch turns off entirely, and the operations the commands call (status, prepare, run argv, policy list/set/remove, remove); `sandbox/sbx.rs` is Docker Sandboxes' `sbx`, the only provider so far: detection, `sbx create`/`run` argv, `sbx policy`, `sbx rm`, with its live tests in `sandbox/sbx/live.rs`; agent-specific bits such as a login go through agents.rs, not the provider; `aws.rs` is the SigV4 re-signing proxy for sandboxes (placeholder key per tab, upstream host derived from the credential scope only, official `aws-sigv4` signer, credentials via `aws configure export-credentials`); hosts are validated the same way as `validHost` in `settings.svelte.ts`; never install or ship a provider). Unit tests sit in a `tests.rs` (or `tests/`) submodule next to the code when they'd push a file past ~600 lines.
- New Tauri commands must also be listed in `build.rs` and allowed in `capabilities/default.json`.

## Commands

- `npm run tauri dev` — run the app
- `npm run check` — svelte-check / TS
- `npm test` — Vitest unit tests
- `npm run coverage` — Vitest with v8 coverage and the `src/lib` thresholds (DOM tests opt in with `// @vitest-environment happy-dom`)
- `cd src-tauri && cargo test` — Rust unit tests
- `npm run lint` — ESLint, Prettier check, `cargo fmt --check` and clippy (`-D warnings`); `npm run format` fixes formatting
- `npm run test:sbx` — live tests against a real, signed-in Docker Sandboxes `sbx` (local only, `#[ignore]`d otherwise; needs `sbx login` and `sbx policy init balanced` once)
- Coverage (local only, not in CI): `cd src-tauri && cargo llvm-cov --summary-only` (`--html` for a report; needs `rustup component add llvm-tools-preview` and `cargo install cargo-llvm-cov`)

## CI

- CI runs on every push to main and every PR, on Linux, macOS and Windows (free, the repo is public). Still verify locally before pushing: `npm run check`, `npm run lint`, `npm test` (or `npm run coverage`), `npm run build`, `cd src-tauri && cargo test`.
- Keep perf/benchmark tests `#[ignore]`d.

## Rules

- Snappiness first: lazy-load pdf.js and Shiki grammars; initial JS < ~300 KB gzipped.
- Only permissive licenses (MIT/Apache/BSD/MPL; SIL OFL for bundled fonts: Geist and JetBrains Mono). No telemetry, no network calls of Orangery's own. The one exception is forwarding a sandboxed agent's AWS requests (`aws.rs`), which the user sets up per profile and which only reaches AWS endpoints.
- Pin exact dependency versions in `package.json` and `Cargo.toml`.
- Capabilities in `src-tauri/capabilities/` must allow only the commands and paths actually used.
- Spawn processes with argv arrays, never shell strings.
- Run git only through `git.rs`'s helpers: a sandboxed agent can write the open folder's `.git`, so its config must never make Orangery run a program (`git_status` uses a sanitized copy of the shared `.git`, cached until its config or entries change; everything gets `core.fsmonitor=false`; status never looks into submodules, `--ignore-submodules=all`, since a child git there would read the submodule's own config).
- Tauri runs sync commands on the main thread, which also carries terminal I/O: anything that touches the disk, git or a child process is an `async` command using `spawn_blocking`.

## Review workflow

- One branch and PR per change; CI and `npm run lint` must pass before merging. Never merge your own PR.
- Every PR gets `/code-review`. A PR that touches a security-critical file also gets `/security-review`: `git.rs` and `git/`, `state.rs` (file confinement), `src-tauri/src/sandbox*`, `mcp.rs`, `aws.rs`, `protocol.rs`, `pty.rs`, `agents.rs`, `cli/`, `agents/orangery-sandbox.sh`, `capabilities/`, or anything that renders file content in the preview. Threat model: the open folder (including `.git`) and a sandboxed agent are untrusted; nothing they write may make Orangery run a program on the host or read outside the open folder.
- Security-critical diffs are read by the user, not only by agents: point them out explicitly in the PR description.
- Lifecycle and timing code (PTY spawn/exit/kill, quit, watchers, flow control) needs a test for the race being touched and a short manual check in the app (`npm run tauri dev`), since unit tests rarely catch races.
- Keep files under ~600 lines; split a module before adding to one that's already past that.
- Update `CLAUDE.md` and the README in the same change as the code they describe.
- Orangery's options on agent launch commands are listed in `src/lib/agent-flags.ts`; the weekly `agent-compat` workflow checks the latest Claude Code, Codex and pi still accept them. Integrations must degrade, never block: if an agent refuses an option, the tab offers its profile's own command (`rejectedFlag`), and the pi extension skips parts whose API changed.
- Every few weeks, run a broad review in parallel agents (security via `/security-review` over the whole codebase, performance, code quality and architecture) and fix what it finds: it catches what per-PR reviews miss.

# Handover: Minimal Claude Code Workbench (Tauri 2)

> **Changes since this handover (Dec 2026):**
>
> - The app is named **Orangery** (was "Claude Workbench"), since it is vendor independent.
> - **Multiple sessions** are in scope: terminal tabs run in parallel, each showing whether it's working, idle, or finished/waiting (output went quiet or the terminal rang its bell).
> - **Vendor independent:** sessions come from user-defined _profiles_ (name + command, e.g. `claude`, `codex`, `aider`). The command is typed into a login shell. Profiles live in `<app config dir>/settings.json`. Claude Code is a default profile, not a requirement.
> - **Sandboxing (Dec 2026):** the first provider is Docker Sandboxes' `sbx` (microVM per tab, same-path live mount, network rules), chosen to meet company policies that require it. It stays optional and external, like `srt` below, which remains a candidate second provider. See `sandbox/` (generic `mod.rs`, one module per provider: `sbx.rs`) and the README. AWS for sandboxes goes through a SigV4 re-signing proxy in Orangery (`aws.rs`), so AWS secrets never enter a sandbox; it is the only place Orangery forwards traffic.

## Goal

A small, very snappy, free and open-source desktop app that replaces VS Code for one workflow:

- **Left:** file tree of an opened folder
- **Center:** read-only preview of the selected file (code, Markdown, PDF, images)
- **Bottom/right:** a real terminal running a shell, where the user runs `claude` (Claude Code)

There's no editing, extensions or LSP. Claude Code does the editing, and the app shows the results live.

## Non-negotiables

1. **Snappy.** Cold start under 1 s, no visible typing lag in the terminal, previews appear instantly on click.
2. **Live.** When Claude Code changes files, the tree and the open preview update automatically.
3. **Free and open.** Only permissively licensed dependencies (MIT/Apache/BSD/MPL). No AGPL, no paid services, no telemetry.
4. **Cross-platform:** macOS and Windows first, Linux should work. On Linux, Tauri uses WebKitGTK, which is slower, so note it and don't optimize for it.

## Stack (all checked Dec 2026: widely used, actively maintained)

**Rust (src-tauri)**

- `tauri` 2.x is the app shell
- `portable-pty` spawns the user's login shell in a PTY
- `notify` watches files (debounced, e.g. via `notify-debouncer-full`)
- `ignore` walks the directory and respects .gitignore
- `tauri-plugin-dialog` provides the open-folder dialog
- `tauri-plugin-opener` opens a file in its default app
- `tokio` is the async runtime that comes with Tauri

**Frontend (src)**

- Svelte 5 + TypeScript + Vite
- `@xterm/xterm` + `@xterm/addon-webgl` + `@xterm/addon-fit` for the terminal
- `pdfjs-dist` for the PDF viewer. **Lazy-load it** on the first PDF.
- `shiki` for code highlighting. Lazy-load grammars per language and use a fine-grained bundle.
- `markdown-it` for Markdown, with Shiki for fenced code blocks
- Images go in an `<img>` via Tauri's asset protocol (`convertFileSrc`), with no library

## Architecture

```
┌──────────────── Svelte UI ────────────────┐
│ FileTree │ Preview (code|md|pdf|img)      │
│          ├────────────────────────────────┤
│          │ Terminal (xterm.js, WebGL)     │
└──────────┴────────────────────────────────┘
        ▲ invoke / Channel / events
┌──────────────── Rust core ────────────────┐
│ pty.rs    : spawn, write, resize, kill    │
│ fs.rs     : list_dir, read_file, watch    │
│ commands  : tauri::command wrappers       │
└───────────────────────────────────────────┘
```

### Terminal data path (most important for snappiness)

- `pty_spawn(cwd, cols, rows, on_data: Channel<Vec<u8>>) -> pty_id`
- A reader thread reads the PTY into a buffer and **flushes in batches** to the Channel, every ~8 ms or at 16–64 KB, whichever comes first (output after a quiet spell, like a keystroke's echo, goes out at once). Never emit one event per read or per byte.
- **Flow control:** the frontend calls `pty_ack(pty_id, bytes)` once xterm has parsed a batch (hidden tabs too). With more than 2 MiB unacknowledged, the flush thread waits until it is below 512 KiB; the bounded reader queue then stops reading, and the kernel blocks the child. Kill and exit release a waiting session.
- Send raw bytes (`Vec<u8>` / ArrayBuffer), not JSON strings. The frontend calls `term.write(Uint8Array)`.
- `pty_write(pty_id, data)` sends keystrokes; it stays a sync command (keystrokes keep their order) and only queues them for the session's writer thread, so a child that doesn't read never blocks the UI. File, git and settings-loading commands are async (`spawn_blocking`), off the main thread that also carries terminal I/O. `pty_resize(pty_id, cols, rows)` runs whenever the fit addon resizes.
- Set `TERM=xterm-256color` and `COLORTERM=truecolor`, and use the user's `$SHELL` as a login shell so `claude` is on PATH. On Windows, use PowerShell or the default from COMSPEC.
- Kill the PTY process tree when the window closes.

### Files

- `list_dir(path)` returns one level at a time (lazy tree expansion), sorted dirs first, .gitignore respected.
- `read_text(path, max_bytes)` caps large files (e.g. 2 MB) and shows a "truncated" note. Detect binary files and don't render them as text.
- Load PDFs and images through the asset protocol, not through IPC. Scope it to the opened folder.
- The watcher on the opened root emits debounced `fs-changed {paths}` events. The tree refreshes the affected nodes, and the preview re-renders if its file changed while **keeping scroll position**.

## Performance rules

- Use xterm.js's WebGL addon and fall back to DOM if WebGL context creation fails.
- Lazy-load pdf.js and Shiki languages. Initial JS bundle under ~300 KB gzipped.
- Render PDF pages lazily as they scroll into view (IntersectionObserver).
- Run Shiki highlighting after first paint: show plain text first, then swap in the highlighted version for big files.
- Use no global state library. Svelte runes are enough.
- Release builds: `lto = true`, `codegen-units = 1`, `opt-level = 3`, `strip = true`.

## MVP scope (build in this order)

1. Scaffold Tauri 2 + Svelte 5 + TS (`create-tauri-app`). Three-pane layout with draggable splitters, persisting sizes.
2. Terminal: PTY + xterm.js + batching + resize. **Acceptance:** `claude` runs, colors and its interactive UI render correctly, and `cat` on a large file doesn't freeze the UI.
3. Open folder plus a lazy file tree with .gitignore support. The terminal starts in that folder.
4. Previews: code (Shiki), Markdown (rendered, with relative images), images, and PDF (with zoom and scroll).
5. Live reload through `notify`.
6. Small extras: remember the last folder, Cmd/Ctrl+P quick-open (fuzzy filename search), light/dark mode that follows the OS, "Open in default app", copy path.
7. Optional sandbox mode with `srt` (see the next section).

## Optional: sandbox mode with Anthropic's sandbox runtime (`srt`)

`srt` (`@anthropic-ai/sandbox-runtime`, Apache-2.0, github.com/anthropic-experimental/sandbox-runtime) wraps the **whole Claude Code process** in OS-level isolation: Seatbelt on macOS, bubblewrap on Linux. It uses no VM or container, so start-up is instant. It's an **optional external dependency**: the app must work fully without it.

**Facts (checked Dec 2026, see code.claude.com/docs/en/sandbox-environments):**

- Install: `npm install -g @anthropic-ai/sandbox-runtime`, under a prefix that isn't in any allowed write path.
- macOS: nothing else needed. Linux/WSL2: `bubblewrap`, `socat`, `ripgrep`. Windows: alpha only (needs a one-time elevated `windows-install`), so mark it **experimental** in the UI.
- Defaults: **network denied, reads allowed everywhere, writes denied** except a few runtime paths.
- Config: JSON via `--settings <path>`. If the file is missing, empty or invalid, srt refuses to start. If no `--settings` is passed and `~/.srt-settings.json` is missing, srt starts with built-in defaults, so a clean start doesn't prove your settings loaded. **Always pass `--settings` explicitly.**
- It's a beta research preview, so the config format may change. Keep the schema mapping in one Rust module.

**Detection**

- Run `srt --version` (with a timeout). On Linux, also check for `bwrap`, `socat` and `rg` on PATH.
- If something is missing, show "Not installed" or "Missing: bubblewrap, socat" with copyable install commands. Never install anything automatically.

**Launch mode**

- Terminal toolbar toggle: **Host shell** (default) or **Sandboxed Claude**.
- In sandboxed mode, the PTY spawns (argv array, never a shell string):
  `srt --settings <app-config-dir>/srt/<project-hash>.json claude [agent args]`, with cwd = the opened folder.
- The app config dir must **not** be writable from inside the sandbox, or Claude could edit its own policy.
- Optional checkbox: "Skip permission prompts" adds `--dangerously-skip-permissions`. Show a warning, and only allow it in sandboxed mode.
- Linux: before the first launch, create `~/.claude/` and `~/.claude.json` (`{}`) if they're missing, because bubblewrap only grants writes to existing paths.

**Generated settings (the app writes this JSON from the UI)**

Required baseline, always included and shown locked in the UI:

- `filesystem.allowWrite`:
  - the opened project folder
  - `~/.claude`
  - `~/.claude.json`
  - the temp dir: `/tmp` on Linux, `/private/tmp` on macOS (Seatbelt checks resolved paths)
- `network.allowedDomains`:
  - `api.anthropic.com`
  - `claude.ai` and `platform.claude.com` (needed for OAuth sign-in; the user can drop them when using an API key)
- `filesystem.denyWrite`: Claude Code config files that could add hooks or MCP servers that would run unsandboxed next time, e.g. `~/.claude/settings.json` and `.claude/settings.json`. Check the current docs for the full list. srt already blocks `.git/hooks`, `.git/config`, `.mcp.json`, `.claude/commands`, `.claude/agents` and shell startup files at the project root.

User settings (per project, stored in the app config):

| Setting                | JSON field                  | UI                                                                        |
| ---------------------- | --------------------------- | ------------------------------------------------------------------------- |
| Allowed websites       | `network.allowedDomains`    | list, wildcards OK (`*.npmjs.org`), presets: npm, PyPI, crates.io, GitHub |
| Blocked websites       | `network.deniedDomains`     | list (wins over allowed)                                                  |
| Extra writable folders | `filesystem.allowWrite`     | folder picker list                                                        |
| Protected files        | `filesystem.denyWrite`      | list, default `.env`                                                      |
| Hidden folders         | `filesystem.denyRead`       | list, default `~/.ssh`, `~/.aws`, `~/.gnupg`, `~/.config/gh`              |
| Local ports            | `network.allowLocalBinding` | checkbox (macOS only; ignored on Linux)                                   |
| Docker socket          | `network.allowUnixSockets`  | checkbox, with a warning (macOS only)                                     |
| Agent args             | after `claude`              | text (e.g. `--continue`)                                                  |

- Show the generated JSON and final command read-only under the form.
- Validate paths (absolute, existing) and domains before saving. Write atomically.

**Violations**

- Blocked actions show up in the terminal as normal errors (e.g. "Connection blocked by network allowlist").
- Nice-to-have: a "Blocked" badge that collects them, from `srt --debug` output, with a one-click "Allow this domain" that edits the settings and asks to restart the session.

**Live reload** works as usual, because Claude writes directly into the opened folder on the host.

**Rules**

- argv only, never a shell string. No hidden retries. srt errors are shown in the terminal as-is.
- Linux caveat (from Anthropic's docs): deny rules are built once at launch, so repos Claude creates later (e.g. `git clone`) aren't covered. Mention this in the UI help text.

## Out of scope

Editing, tabs for multiple terminals (maybe later), git UI, extensions, settings UI beyond the basics, VM/container sandboxes (maybe later: microsandbox for VM-level isolation).

## Acceptance checklist

- [ ] Cold start under 1 s on a recent machine (release build)
- [ ] Typing in the terminal feels instant, and Claude Code's UI renders correctly, including resizing
- [ ] 10 MB of terminal output streams without the UI freezing
- [ ] Clicking a file shows its preview in under 100 ms (excluding very large PDFs)
- [ ] Edits made by Claude Code appear in the tree and preview within ~300 ms
- [ ] No network calls, no telemetry; licenses audited with `cargo deny` + `license-checker`
- [ ] Without `srt` installed, the app works fully and the sandbox UI just shows "Not installed"
- [ ] With `srt`, sandboxed mode runs Claude Code in the opened folder, signs in, and edits still show up live
- [ ] From inside the sandbox, Claude can't write outside the allowed paths, can't read `~/.ssh`, and can't reach a non-allowed domain (test each one)
- [ ] The settings file and command preview match exactly what gets spawned

## Notes for the implementer

- Check current Tauri 2 docs for Channels, the asset protocol scope and capabilities (permissions). The capability files must allow only the commands and paths we use.
- Pin dependency versions in `Cargo.toml` and `package.json`.
- Keep the Rust core small and testable: put PTY batching and directory listing behind plain functions with unit tests.

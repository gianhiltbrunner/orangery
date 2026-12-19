<p align="center"><img src="design/icon.png" width="128" alt=""></p>

# Orangery

A small, snappy, open-source desktop app for one workflow: browse a folder, preview files, review what changed, and run coding agents (Claude Code, Codex, Aider, …) in real terminals next to them. The agents do the editing; the app shows the results live.

- **Left:** file tree (respects `.gitignore`), updates live. Right-click a file or folder to create, copy its path, send it to a session or move it to the Trash (⌘⌫); the button above the tree collapses every folder.
- **Center:** preview (code, Markdown, PDF, images) that reloads when files change; **File | Changes** shows a file's uncommitted git diff, and **Edit** allows quick edits (⌘S saves, never silently overwriting an agent's newer version). Changed files are marked in the tree. In rendered Markdown, task lists (`- [ ]`) are checkboxes you can tick, as on GitHub, and a double-click on a paragraph, list item or heading edits it in place, in the editor's font with its keys shown below (Enter saves, Shift+Enter for a new line, Escape cancels): handy for answering an agent's checklist or questions without leaving the preview. Only those lines change in the file.
- **Sessions:** terminal tabs running in parallel; they take the full height when no file is open. Each session comes from a profile you define in Settings: a name and a command typed into your login shell. A tab is named by its program's terminal title (Claude Code, Codex and opencode name their sessions; for pi, Orangery names it from your first message and then a short generated title); double-click a tab to rename it yourself. Tabs you aren't looking at keep running and notifying, but don't draw.

- **Folders:** the folder name in the sidebar is a switcher. Each folder keeps its own tabs, which keep running while you look at another folder.
- **Attention:** a tab turns amber when its program needs you (terminal notifications OSC 9/777/99, the bell, progress reports, or output going quiet after real work). If you can't see that tab, you also get a desktop notification and a Dock badge.
- **Restart-safe:** every window's tabs, names, order, folders and open file are saved. Restored tabs show their last title and start when you first open them, using the profile's _resume_ command (e.g. `codex resume --last`) if set. Each Claude tab resumes its own conversation: a small `SessionStart` hook (passed with `--settings`) tells Orangery which conversation the tab runs, so it follows `/clear`, `/resume` and compaction.

- **Agents:** built-in profiles for Claude Code, Codex, opencode and pi connect each to Orangery's small MCP server (via flags/env in their command, no config edits), so the agent can read your preview selection (`get_selection`) and show you files (`open_file`). Your own profiles get the same when they run one of these programs (e.g. `claude --model opus`); a profile's `agent` setting overrides the guess, `none` turns it off. If an agent ever refuses one of Orangery's options (it changed, or Orangery is out of date), the tab offers to start your profile's own command instead. Select lines and press **L** to type an `@path#L10-20` mention into the active session; right-click a file for the same.

Shortcuts (macOS ⌘ / elsewhere Ctrl+Shift): **O** open folder, **N** new file, **B** show/hide files, **L** send selection to session, **E** edit the shown file, **T** new session from the first profile, **1–9** switch session, **,** settings. **⌘⌫** (elsewhere Delete) moves the selected tree item to the Trash; **Esc** in the preview closes it. **Shift+Enter** starts a new line in the prompt of Claude Code, Codex, opencode and pi instead of sending it. Settings › Shortcuts lists them all.

Built with Tauri 2 (Rust) and Svelte 5 + TypeScript + Vite. macOS and Windows first; Linux works but WebKitGTK is slower.

## Install (macOS)

```sh
brew install --cask gianhiltbrunner/tap/orangery
```

Update with `brew upgrade --cask orangery`. You can also download the zip from [Releases](https://github.com/gianhiltbrunner/orangery/releases) and drag `Orangery.app` to Applications. It's a universal build for Apple Silicon and Intel.

The app isn't notarized by Apple. The cask removes the quarantine flag for you. If you installed from the zip and macOS says it can't verify the app, run `xattr -dr com.apple.quarantine /Applications/Orangery.app` once.

Windows and Linux: build from source (below).

## Getting started

1. Open a folder (⌘O).
2. Open **Settings** (⌘,) → **Sessions** and turn on the agents you use. None are on by default, and Orangery doesn't install them: `claude`, `codex`, `opencode` or `pi` must already be on your `PATH`. You can also add your own profile (any command, e.g. `aider` or a plain shell).
3. Click **+** in the tab bar to start a session.

Orangery has no telemetry and makes no network calls of its own. The MCP server listens on 127.0.0.1 only, with a separate token for each session.

## Sandboxed agents (Docker Sandboxes)

Agents can run in a sandbox. Sandbox providers sit behind an adapter; the one supported today is [Docker Sandboxes](https://docs.docker.com/ai/sandboxes/): a microVM per tab that sees only the session's folder (mounted at the same path, so previews update live), with network access set by rules and credentials kept on the host. Orangery doesn't ship or install it: install `sbx` yourself (macOS: `brew trust docker/tap && brew install docker/tap/sbx`, Windows: `winget install -h Docker.sbx`) and sign in once with `sbx login`. Docker Desktop isn't needed.

- **Per profile:** Settings → Sessions → a profile → _Runs in: Docker Sandbox_, with the agent's own allowed and blocked hosts. Claude, Codex, opencode and plain shells can run in one. Their tabs have a green frame, and their terminals a green edge.
- **When an agent hits a blocked host,** it can ask for it (through Orangery's MCP server). You choose **Allow for this tab**, **Always for _profile_** (added to that profile's allowed hosts, so its new tabs get it too) or **Deny**. Hosts allowed for one tab show on it as _+1_. Pointing at a sandboxed tab lists everything its sandbox can reach: its folders (read and write or read-only) and its allowed hosts, the tab's own marked. The label above the terminal shows the same in short.
- **Settings → Sandbox:** whether `sbx` is installed, **Agents must run in a sandbox** (agents never start on the host, plain shells still do), **Orangery's MCP server** (turn it off where local MCP servers must run in a sandbox; it then isn't started at all), and `sbx`'s global network rules.
- Each tab gets its own sandbox (`orangery-<tab id>`), so a restored tab continues its own conversation; closing the tab removes it.
- Orangery comes along: a read-only folder in each sandbox holds a small `orangery` script (`open`, `edit`, `selection`, `status`) that is also `$EDITOR`, plus the agent's MCP config. It reaches Orangery through `sbx`'s proxy (`host.docker.internal`), with an allow rule for Orangery's port on that sandbox only and a token per tab. Turning off **Orangery's MCP server** turns all of this off.
- **The folder is shared, `.git` included.** Orangery's own git calls (the file tree's status and diffs) ignore anything in a repository's config that would run a program, so an agent can't use them to get out. Your own git on this computer doesn't: after a sandboxed agent has worked in a repository, check `.git/config` and `.git/hooks` before running git commands there outside the sandbox.
- **More folders:** a sandboxed profile can add folders besides the session's, read-only unless you allow writing (`orangery profile edit <id> --folder <path>[:rw]`). They're given when a tab's sandbox is created; the whole disk and your home folder can't be added.
- **Claude without logging in each time:** every tab gets a fresh sandbox, so Claude would start signed out. Run `claude setup-token` once on your computer and store the token under Settings › Sandbox (or `pbpaste | orangery sandbox claude-login set`). Orangery keeps it in a file only you can read and hands it to each Claude sandbox through `sbx run --env-file`, never on a command line. Like a `/login`, the token is then inside the sandbox; revoke it on claude.ai if one may have leaked it.
- **AWS without the secret in the sandbox:** add one or more host AWS profiles (ideally dedicated, minimal roles; up to 8), each with its region, under **Credentials** on a sandboxed profile's page (collapsed, with what's set shown beside it) and mark one the default. The sandbox gets an AWS config that points at Orangery, with a section per profile under its own name and a placeholder key for each (`[default]` is the default one), so the agent picks one with `--profile` or `AWS_PROFILE` as usual; each profile you add widens what it can do. Removing a profile revokes it at each tab's next start, restored tabs included. Orangery signs each request again on your computer with the credentials of the profile its key stands for (from `aws configure export-credentials`, so SSO and roles work) and forwards it to the real AWS endpoint, derived from the request's service and region only. Calls that would hand the sandbox AWS credentials of its own (`sts:GetSessionToken`, `sts:AssumeRole`, `iam:CreateAccessKey`, …) are refused; everything else the profiles allow works, so give them only what the agent needs. Plain header secrets (GitHub, OpenAI, internal APIs) are what `sbx secret` already handles.

## CLI

Every Orangery session has a `orangery` command on its `PATH`, so agents and scripts can drive the app from a shell (run `orangery help`):

```sh
orangery open docs/plan.md:10-20         # show a file in the preview (--diff for its changes)
orangery edit --wait msg.txt             # edit a file in Orangery, return when you click Done
orangery selection                       # print what's selected in the preview
orangery status attention "Allow edit?"  # report this session's state, e.g. from agent hooks
orangery settings set theme nord         # theme, uiFont, uiScale, terminalFontSize, ... (`settings keys`)
orangery profile add --name Aider --command aider
orangery profile enable codex
orangery profile edit codex --sandbox sbx --allow-host registry.npmjs.org
orangery sandbox status                  # sbx installed? agents forced into sandboxes? MCP server on?
orangery sandbox allow 192.168.1.10      # sbx's global network rules: allow, block, remove, rules
```

`open`, `edit`, `selection` and `status` work inside Orangery sessions only (they use the session's token). Sessions set `EDITOR="orangery edit --wait"`, so `git commit`, Claude Code's Ctrl+G and other programs that open an editor use Orangery's; an `export EDITOR=…` in your shell config still wins. `settings` and `profile` edit the settings file with the same checks as the Settings dialog, and the running app picks changes up at once. A profile added from outside is announced in the app, since profiles are commands Orangery runs. Outside a session the CLI is the app's executable itself (`/Applications/Orangery.app/Contents/MacOS/Orangery settings …`), and `$ORANGERY_BIN` points to it inside one.

## Build from source

### Prerequisites

- Node.js 22.18+ (CI uses 26)
- Rust (stable) via [rustup](https://rustup.rs)
- Platform prerequisites: <https://v2.tauri.app/start/prerequisites/>

With [mise](https://mise.jdx.dev), `mise install` in the repo gets Node and Rust in the versions CI uses (`mise.toml`).

### Develop

```sh
npm install
npm run tauri dev
```

### Release build

```sh
npm run tauri build
```

The tests run with `npm test` and `cd src-tauri && cargo test`; `npm run check` type-checks, `npm run lint` runs ESLint, Prettier, rustfmt and clippy (CI fails on any of them), and `npm run format` fixes formatting.

### Benchmarks

- `node scripts/perf.mjs` measures the app's own startup, terminals and idle cost (see [docs/PERFORMANCE.md](docs/PERFORMANCE.md)).
- `scripts/compare/run.sh` compares startup, opening files and memory with VS Code on the same project, timed from outside the same way for both; `scripts/compare/run.sh load` measures keystroke echo, opening files and a live preview while 5 tabs flood output and files change, like during an `npm install`. macOS only; see [scripts/compare/README.md](scripts/compare/README.md).
- A weekly CI job checks that the latest Claude Code, Codex and pi still accept the options Orangery adds to their commands.

### Publishing a release (maintainer)

Bump `version` in `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml` and `package.json`, commit, then:

```sh
scripts/release.sh --publish
```

This builds a universal `Orangery.app` and zips it. It tags `v<version>`, creates the GitHub release and updates the cask in [gianhiltbrunner/homebrew-tap](https://github.com/gianhiltbrunner/homebrew-tap). Without `--publish` it only builds the zip, in `release/`.

## License

MIT

Agent icons for Claude Code, opencode, pi and Gemini come from [Simple Icons](https://simpleicons.org) (CC0); the logos are trademarks of their owners and only identify which tool a tab runs. Other agents get a generic icon.

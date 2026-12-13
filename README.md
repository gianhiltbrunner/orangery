# Pitwall

A small, snappy, open-source desktop app for one workflow: browse a folder, preview files, review what changed, and run coding agents (Claude Code, Codex, Aider, …) in real terminals next to them. The agents do the editing; the app shows the results live.

- **Left:** file tree (respects `.gitignore`), updates live
- **Center:** preview (code, Markdown, PDF, images) that reloads when files change; **File | Changes** shows a file's uncommitted git diff, and **Edit** allows quick edits (⌘S saves, never silently overwriting an agent's newer version). Changed files are marked in the tree.
- **Sessions:** terminal tabs running in parallel; they take the full height when no file is open. Each session comes from a profile you define in Settings: a name and a command typed into your login shell. Double-click a tab to rename it.

- **Folders:** the folder name in the sidebar is a switcher. Each folder keeps its own tabs, which keep running while you look at another folder.
- **Attention:** a tab turns amber when its program needs you (terminal notifications OSC 9/777/99, the bell, progress reports, or output going quiet after real work). If you can't see that tab, you also get a desktop notification and a Dock badge.
- **Restart-safe:** tabs, names, order and folders are saved. Restored tabs start when you first open them, using the profile's *resume* command (e.g. `claude --continue`) if set.

- **Agents:** built-in profiles for Claude Code, Codex, opencode and pi connect each to Pitwall's small MCP server (via flags/env in their default command, no config edits), so the agent can read your preview selection (`get_selection`) and show you files (`open_file`). Select lines and press **L** to type an `@path#L10-20` mention into the active session; right-click a file for the same.

Shortcuts (macOS ⌘ / elsewhere Ctrl+Shift): **O** open folder, **L** send selection to session, **B** show/hide files, **T** new session from the first profile, **1–9** switch session, **,** settings. **Esc** in the preview closes it.

Built with Tauri 2 (Rust) and Svelte 5 + TypeScript + Vite. macOS and Windows first; Linux works but WebKitGTK is slower.

See [docs/HANDOVER.md](docs/HANDOVER.md) for the full spec, MVP order and acceptance checklist.

## Prerequisites

- Node.js 20+
- Rust (stable) via [rustup](https://rustup.rs)
- Platform prerequisites: <https://v2.tauri.app/start/prerequisites/>

## Develop

```sh
npm install
npm run tauri dev
```

## Release build

```sh
npm run tauri build
```

## License

MIT

Agent icons for Claude Code, opencode, pi and Gemini come from [Simple Icons](https://simpleicons.org) (CC0); the logos are trademarks of their owners and only identify which tool a tab runs. Other agents get a generic icon.

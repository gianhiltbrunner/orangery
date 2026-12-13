# Claude Workbench

A small, snappy, open-source desktop app for one workflow: browse a folder, preview files read-only, and run coding agents (Claude Code, Codex, Aider, …) in real terminals next to them. The agents do the editing; the app shows the results live.

- **Left:** file tree (respects `.gitignore`), updates live
- **Center:** read-only preview (code, Markdown, PDF, images), reloads when files change
- **Bottom:** terminal tabs, one per session, running in parallel. Each session comes from a profile you define (⚙ in the tab bar): a name and a command typed into your login shell.

Shortcuts (macOS ⌘ / elsewhere Ctrl+Shift): **O** open folder, **T** new session from the first profile, **1–9** switch session, **,** edit profiles.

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

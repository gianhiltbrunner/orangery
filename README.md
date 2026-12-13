# Claude Workbench

A small, snappy, open-source desktop app for one workflow: browse a folder, preview files read-only, and run Claude Code in a real terminal next to them. Claude Code does the editing; the app shows the results live.

- **Left:** file tree (respects `.gitignore`)
- **Center:** read-only preview (code, Markdown, PDF, images)
- **Bottom:** terminal (PTY + xterm.js) where you run `claude`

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

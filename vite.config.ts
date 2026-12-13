/// <reference types="vitest/config" />
import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";

const host = process.env.TAURI_DEV_HOST;

// https://v2.tauri.app/start/frontend/vite/
export default defineConfig({
  plugins: [svelte()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: host || "127.0.0.1",
    hmr: host ? { protocol: "ws", host, port: 1421 } : undefined,
    watch: { ignored: ["**/src-tauri/**", "**/.claude/**"] },
  },
  test: {
    // Agent worktrees live under .claude/; their copies aren't ours to run.
    exclude: ["**/node_modules/**", "**/.claude/**"],
  },
  envPrefix: ["VITE_", "TAURI_ENV_*"],
  // The highlight worker lazy-loads grammars, which needs ES module output.
  worker: { format: "es" },
  build: {
    target: process.env.TAURI_ENV_PLATFORM === "windows" ? "chrome105" : "safari15",
    minify: !process.env.TAURI_ENV_DEBUG,
    sourcemap: !!process.env.TAURI_ENV_DEBUG,
    // Budget is ~300 KB gzipped for the initial bundle; xterm alone is ~500 KB raw.
    chunkSizeWarningLimit: 800,
  },
});

/// <reference types="vitest/config" />
import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import { svelteTesting } from "@testing-library/svelte/vite";

const host = process.env.TAURI_DEV_HOST;

// https://v2.tauri.app/start/frontend/vite/
export default defineConfig({
  // svelteTesting only acts under Vitest: browser build of Svelte + DOM cleanup.
  plugins: [svelte(), svelteTesting()],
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
    // Pure modules run in Node; DOM tests opt in with `// @vitest-environment happy-dom`.
    environment: "node",
    coverage: {
      provider: "v8",
      include: ["src/**/*.{ts,svelte}"],
      // perf-run.ts only runs in the real app under ORANGERY_PERF (scripts/perf.mjs).
      exclude: ["src/**/*.test.ts", "src/test/**", "src/lib/perf-run.ts"],
      reporter: ["text", "html"],
      // Floors a few points under what the suite reaches, so coverage can't
      // silently regress. Terminal, PdfView and pdf.ts (xterm/WebGL, pdf.js)
      // are untested and count against these.
      thresholds: {
        "src/lib/**": { lines: 86, statements: 88, functions: 90, branches: 85 },
      },
    },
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

# Performance

Measured on an Apple M5 Pro, 48 GB, macOS 27.2, release build, Dec 2026.
"Before" and "after" bracket the first performance pass: the code at 358874a plus the measuring hooks, and the same code with the changes below.
Times are medians of 3–8 runs. Runs vary by about ±20 ms.

| Target                                                               | How measured                                                                         | Before                                                                           | After                                                                    |
| -------------------------------------------------------------------- | ------------------------------------------------------------------------------------ | -------------------------------------------------------------------------------- | ------------------------------------------------------------------------ |
| Cold start < 1 s to a usable window (tree + terminal prompt painted) | `perf.mjs --scenario startup`, from spawn to first tree row and first terminal paint | 378 ms                                                                           | 360 ms (no change, within noise)                                         |
| … in a big repo (20k files + 100k in an ignored `node_modules`)      | same, `--files 20000 --ignored 100000`                                               | 814 ms (folder open: 742 ms)                                                     | 359 ms (folder open: 288 ms)                                             |
| Typing feels instant                                                 | keystroke → echo bytes in the page / painted (`--scenario full`)                     | 7 / 8 ms                                                                         | 1 / 2 ms                                                                 |
|                                                                      | Rust only: PTY write → batch emitted (`perf_pty_echo_latency`)                       | 6.0 ms                                                                           | 0.06 ms                                                                  |
| 10 MB of output doesn't freeze the UI                                | `cat` of a 10 MB colored log: parsed by xterm; longest timer gap                     | 158 ms (64 MB/s); 23 ms                                                          | 147 ms (69 MB/s); 22 ms                                                  |
| Preview < 100 ms after a click (until painted)                       | click a tree row, wait for the text, then the next frame                             | small.ts 37, medium.ts (40 KB) 268, big.ts (290 KB) 534, notes.md 179, lib.rs 47 | 20, 10, 12, 69, 10                                                       |
|                                                                      | … until syntax colors show (Shiki, now in a worker)                                  | small.ts 439 (cold), medium 268, big 535                                         | 448 (cold), 266, 310 — no longer blocks the page                         |
| Agent edits show up in ~300 ms                                       | write a file through IPC → new row in the tree / open preview shows the new text     | 109 / 104 ms                                                                     | 96 / 109 ms                                                              |
| Initial JS < ~300 KB gzipped                                         | `npm run build`, startup chunk                                                       | 162.7 KB (main: 164.0)                                                           | 162.8 KB; on the merged code 164.0 → 162.8 KB (settings dialog now lazy) |
| `git diff` view in a 30k-file repo                                   | `perf_git_large_repo` (`git::file_diff`)                                             | 104 ms                                                                           | 32 ms                                                                    |
| Watcher start in a big folder                                        | `perf_watch_setup_big_tree` (10k files + 50k in `node_modules`)                      | 170 ms                                                                           | 0.4 ms                                                                   |
| Idle CPU, 6 shell tabs                                               | `--scenario idle`, CPU time of the app and its WebKit processes over 20 s            | 1.4–1.65 % of one core                                                           | 1.45 % (unchanged)                                                       |
| Memory per terminal tab                                              | `--scenario idle`, RSS 1 → 6 tabs                                                    | 7 MB empty; ~55 MB with full 10k-line scrollback                                 | same                                                                     |

Unchanged and fine: `list_dir` on a 10k-entry folder 9–11 ms, on a root with a 30k-file ignored `node_modules` 0.1 ms; `read_text` at the 2 MB cap 0.6–1 ms (+0.6 ms JSON); MCP tool call over HTTP 0.06–0.14 ms; watcher write → callback ~100 ms (75 ms debounce); 5000 files created → last event 350 ms in 10 callbacks; 10k writes in an ignored `target/` → nothing reaches the UI; PTY throughput 160 MB/s with `cat`. `git status` in a 30k-file repo takes 65 ms and runs off the main thread, coalesced to once per 400 ms.

## What changed and why

- **Preview: Shiki in a Web Worker** (`highlight.worker.ts`, `highlighter.ts`). Highlighting ran on the page's thread right after the plain text was inserted, so the plain text never painted before Shiki finished: 270 ms for a 40 KB file, 530 ms for 290 KB. Markdown waited for all its code blocks too. Now plain text paints at once and the colored version replaces it; Markdown renders without colors first. Inserting the highlighted HTML still costs the page ~20 ms (40 KB) to ~160 ms (290 KB), after the text is already visible. Grammar chunks are no longer bundled twice, so `dist` shrank from 15 to 11 MB.
- **PTY output after a quiet spell goes out at once** (`pty::run_batcher`). Every keystroke echo used to wait out the 4 ms batching interval (6 ms in practice). Now only output that closely follows other output is batched, so streaming still arrives as ~64 KB / 4 ms batches (161 batches for 10 MB, as before).
- **Watcher without a file-ID cache** (`fs::watch`). On macOS and Windows, `notify-debouncer-full`'s default cache walked and stat'ed the whole folder, including `node_modules`, `target/` and `.git`, when a folder was opened, and walked every new folder later. It only pairs up renames, and we only need the changed paths; both sides of a rename still arrive (new test). This took 450 ms off opening a big repo.
- **`git::file_diff` asks git about one path** instead of running a full `git status`. Added, deleted and renamed entries still use the full status, because rename detection needs both paths.
- **Settings dialog lazy-loaded**, so the startup chunk shrinks by about 1.3 KB gzipped. This more than covers the ~0.1 KB the perf hooks add.

## Tried or considered, not done

- **Cold start.** About 360 ms total: ~45 ms before the menu is built (Tauri and AppKit setup), ~80 ms to create the WKWebView, ~55 ms until the HTML loads, ~63 ms to parse and run the 584 KB bundle, then ~70 ms for settings → folder → tree → font → xterm → shell prompt. It's well under target. Making xterm lazy wouldn't help, because the terminal is part of "usable". The first launch of a newly built binary adds ~250 ms before `main` (macOS checking the new binary); later launches don't.
- **Disposing WebGL for hidden tabs.** Each extra tab adds only ~3 MB to the GPU process. The tab cost is xterm's scrollback in the page (~50 MB per 10k-line buffer, plus garbage from parsing), so this would cost tab-switch time for little memory. A smaller `scrollback` would save memory but changes behavior, so it wasn't done.
- **Idle CPU.** About 1.4 % with 1 or 6 tabs, about the same as WebKit's own baseline. The 500 ms status tick writes no state when nothing changes, git status is only run on file events, and xterm already pauses rendering for hidden terminals. Nothing worth fixing.
- **Pre-warming the highlight worker.** The first highlight costs ~450 ms (worker start, Shiki, grammar, JIT warm-up), but it's off the page's thread now. Pre-warming would spend memory on every launch.

## Not measured

- A true cold boot (empty disk cache): runs repeat on a warm machine.
- Windows and Linux. The perf mode works there, but the runner samples processes with macOS `ps` and WebKit process names.
- Typing while 10 MB streams: the tty driver queues echoes behind output in the PTY, which the app can't speed up. The UI's longest stall while streaming was 22 ms.
- PDFs (excluded by the target).

## Rerunning

Rust hot paths (ignored by default, so `cargo test` and CI stay fast):

```sh
cd src-tauri && cargo test --release perf_ -- --ignored --nocapture --test-threads=1
```

The real app: `ORANGERY_PERF=<dir>` makes the app read its settings from `<dir>`, never your own. It opens its window unfocused, unfocusable and off-screen, with no Dock icon, and doesn't activate. It runs a scenario from inside the page: clicking tree rows, writing files through IPC and typing into the PTY, never with OS input. Then it writes `<dir>/report.json` and quits. `scripts/perf.mjs` builds a fixture repo in the temp dir, runs the app N times and prints medians:

```sh
npm run tauri build -- --no-bundle
node scripts/perf.mjs --scenario startup --runs 8           # cold start breakdown
node scripts/perf.mjs --scenario startup --files 20000 --ignored 100000
node scripts/perf.mjs --scenario full --runs 3              # previews, watcher → UI, terminal echo and 10 MB stream
node scripts/perf.mjs --scenario idle --runs 2              # CPU over 20 s and RSS with 1 and 6 tabs
node scripts/perf.mjs --bin path/to/other/Orangery ...       # compare two builds
```

`--shell` sets `SHELL` for the terminals; by default it's your own login shell, so its startup time counts. `node scripts/bench-highlight.mjs` times Shiki and markdown-it in Node. Expect relative numbers only: the app runs JavaScriptCore, where the first highlight of a big file is several times slower.

The hooks cost nothing when the variable is unset. Rust does one env lookup. The page does one property check per hook, and `perf-run.ts` is never loaded.

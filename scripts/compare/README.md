# Orangery vs VS Code

`run.sh` times Orangery and VS Code the same way, from outside, on this Mac:

- **Startup:** launch → window on screen → window content stops changing (5 launches: the first, then the median of the rest).
- **Opening files:** click a file in each app's file tree → window content stops changing (3 KB to 20 MB, 3 rounds, median).
- **Memory:** physical footprint of the app and every helper process it owns (WebKit or Electron), as Activity Monitor counts it.

Both apps get a fresh profile and open the same generated project in `/Users/Shared/orangery-bench/project`. VS Code runs without extensions, welcome page, trust prompt or AI panel, with a non-blinking cursor; Orangery runs with `ORANGERY_CONFIG_DIR` pointing at its own fresh folder, so your real tabs and settings aren't touched.

Run it in Terminal, with Orangery and VS Code quit:

```sh
/Users/Shared/orangery-bench-tool/run.sh
```

The first run asks for **Screen Recording** (to see when a window's content changes; only the measured window is sampled, nothing is saved) and **Accessibility** (to find and click files in the tree) for Terminal. Allow both, quit and reopen Terminal, and run it again. Don't touch the mouse while it runs.

Results: `/Users/Shared/orangery-bench/results/results-<time>.md` (and `.json` with every run).

Caveats: change detection samples the window at up to 120 fps, so times are ±10 ms. Orangery's preview shows at most the first 2 MB of a file. "Ready" means the window stopped changing for 1 s; for VS Code that can include background work like indexing the project.

## Under load: `run.sh load`

Orangery only, about 8 minutes: how it holds up while agents work. In three phases (idle; 5 tabs printing a 300 KB file in a loop; and also a flood of file changes in the open folder, like an `npm install`) it measures:

- **Keystroke echo:** 32 letters typed into the active terminal (running `cat`) → drawn on screen (30 samples: median, 95th percentile, worst).
- **CPU** of Orangery and its WebKit helpers, in % of one core.
- **Opening files** from the tree, and **following a file an agent rewrites**: live.txt is rewritten every 0.7 s while open; time until the preview shows it.
- **Memory.**

Results: `/Users/Shared/orangery-bench/results/load-<time>.md`. Don't touch the mouse or keyboard while it runs: it types into Orangery.

## Freeze probe: `run.sh freeze`

Reproduces the 5-tab flood (about 1 minute) and records where the time goes: CPU per process (Orangery, WebKit's page, GPU and network processes), their call stacks (`sample`, which needs your password once for WebKit's hardened processes), and keystroke echo before and during the flood. Results: `/Users/Shared/orangery-bench/results/freeze-<time>/`.

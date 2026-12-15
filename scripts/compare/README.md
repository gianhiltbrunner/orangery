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

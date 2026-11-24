# Memory measurements

Method: `node scripts/measure-memory.mjs` (`pnpm measure`) sums the macOS physical
footprint (`/usr/bin/footprint`, MiB) of **all** of an app's processes, including the
WebKit helper processes (WebContent, Networking, GPU). For Gitlane the app is launched
with `~/code/team-repo` and a fresh `GITLANE_DATA_DIR`, left idle for a settle time (default
60 s), then measured: the app pid, its descendants, and `com.apple.WebKit.*` processes
that appeared after launch. WebKit helpers are launched by launchd, so other apps
starting WebKit views during the settle window could be miscounted. For GitKraken, every
process whose executable lives under `GitKraken.app` is measured. Target (from Phase 1):
only `~/code/team-repo` open and idle, total <= 1/3 of GitKraken and <= 300 MB; peak <= 450 MB.

## Phase 0 baseline

Date: 2026-11-24. Git sha: d69bf81 (commit of the measured build and measurement script; app code unchanged since 97860ca). Debug build (`pnpm tauri build --debug`), settle 60 s.
Phase 0 has no target to meet.

Gitlane on `~/code/team-repo`:

| pid   | process                     | MB   | PEAK MB |
|-------|-----------------------------|------|---------|
| 41050 | com.apple.WebKit.WebContent | 31.7 | 54.6    |
| 41047 | gitlane                     | 24.0 | 25.2    |
| 41048 | com.apple.WebKit.GPU        | 11.2 | 70.5    |
| 41049 | com.apple.WebKit.Networking | 5.4  | 7.2     |
| **TOTAL** |                         | **72.2** | |
| **PEAK TOTAL** (upper bound: sum of per-process peaks, may not coincide) | | | **157.6** |

Run-to-run variance is large at this size: an earlier identical run gave TOTAL 99.7 MB
(WebContent 53.1). Peaks are footprint's `phys_footprint_peak` since each process started.

GitKraken (repos open: unknown — not a like-for-like comparison; re-measure with only
team-repo open): TOTAL **1200.4 MB** over 9 processes (largest: one Renderer at 750.3 MB,
a Helper at 195.2 MB, the main process at 158.5 MB).

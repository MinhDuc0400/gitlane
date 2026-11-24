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

Date: 2026-11-24. Git sha: 97860ca. Debug build (`pnpm tauri build --debug`), settle 60 s.
Phase 0 has no target to meet.

Gitlane on `~/code/team-repo`:

| pid   | process                     | MB   |
|-------|-----------------------------|------|
| 37292 | com.apple.WebKit.WebContent | 53.1 |
| 37288 | gitlane                     | 25.0 |
| 37290 | com.apple.WebKit.GPU        | 15.4 |
| 37291 | com.apple.WebKit.Networking | 6.1  |
| **TOTAL** |                         | **99.7** |

GitKraken (repos open: unknown — not a like-for-like comparison; re-measure with only
team-repo open): TOTAL **1200.4 MB** over 9 processes (largest: one Renderer at 750.3 MB,
a Helper at 195.2 MB, the main process at 158.5 MB).

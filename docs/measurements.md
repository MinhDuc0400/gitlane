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

## Phase 1

Date: 2026-11-25. Git sha: ae0964a (the measured build; this commit only adds the generator/script changes and these numbers). Release build: `pnpm tauri build`, which compiled `target/release/gitlane` but then failed in the unrelated DMG step (Finder AppleScript timeout); the measured binary is that release executable (no bundle). Settle 60 s, fresh `GITLANE_DATA_DIR` per run, three runs per repo. Sizes are MiB. `first_paint` is the `GITLANE_PERF first_paint=<ms>` line the app printed.

The 100k fixture `~/code/.gitlane-fixtures/synthetic-100k` was regenerated with the updated generator (default options, `commits=100000`, `merges=35000`, 600 remote branches).

### Gitlane on `~/code/team-repo`

| run | WebContent | gitlane | GPU | Networking | TOTAL | PEAK TOTAL | first_paint |
|-----|-----------|---------|-----|------------|-------|------------|-------------|
| 1 | 83.5 (peak 151.5) | 26.0 (28.2) | 15.2 (81.7) | 6.2 (7.5) | **130.9** | 268.9 | 170 ms |
| 2 | 81.8 (112.2) | 25.9 (28.5) | 14.3 (83.5) | 5.5 (7.6) | **127.4** | 231.9 | 137 ms |
| 3 | 82.5 (131.8) | 25.9 (28.4) | 14.0 (80.9) | 5.5 (7.4) | **127.9** | 248.5 | 132 ms |

### Gitlane on `synthetic-100k`

| run | WebContent | gitlane | GPU | Networking | TOTAL | PEAK TOTAL | first_paint |
|-----|-----------|---------|-----|------------|-------|------------|-------------|
| 1 | 81.0 (peak 129.9) | 41.5 (54.4) | 15.3 (81.6) | 6.5 (7.5) | **144.2** | 273.3 | 1007 ms |
| 2 | 78.5 (129.7) | 40.4 (54.8) | 14.4 (80.8) | 5.4 (7.3) | **138.8** | 272.5 | 1033 ms |
| 3 | 81.1 (129.7) | 40.8 (53.7) | 16.1 (80.8) | 6.2 (7.3) | **144.2** | 271.5 | 927 ms |

### Core perf tests (`cargo test -p gitlane-core --release -- --ignored`)

| test | result |
|------|--------|
| `layout::tests::perf_100k_rows` | 8.5 ms (885,720 segments, width 18) |
| `index::tests::perf_synthetic_100k` | load 1008 ms on the first run (cold: right after regenerating the fixture, which tripped the test's 700 ms assertion), then 223.7 ms and 221.3 ms warm; 100,000 commits, 662 refs, 7.4 MiB heap |
| `view::tests::perf_synthetic_100k` | build unfiltered 4.8 ms, solo main 4.4 ms, rows(0,200) 0.03 ms |
| `refs::tests::team_repo_side_panel` | 215.8 ms (44 local, 546 remote, 29 stashes, 1 worktree) |

### GitKraken

Measured while it was already running (9 processes): TOTAL **1193 MiB**, PEAK TOTAL 2213.7 MiB (largest: a Renderer at 729.8 MiB). Which repos it had open is unknown (could not be checked), so this is **not** a verified like-for-like figure; re-measure with only team-repo open. For reference, Gitlane's worst team-repo TOTAL (130.9) is 11.0% of this figure.

### Target check

| target | result |
|--------|--------|
| first paint < 500 ms on team-repo | PASS, worst 170 ms |
| first paint < 1 s on 100k | **FAIL**: 1007 ms and 1033 ms (run 3: 927 ms); worst 1033 ms |
| idle TOTAL <= 300 MiB | PASS, worst 144.2 MiB |
| <= 1/3 of GitKraken | pending a like-for-like GitKraken measurement (indicative: 11%) |

No code was tuned. The 100k first paint sits right at the limit; the core index load is about 220 ms warm, so the rest is the first rows/graph render and IPC.

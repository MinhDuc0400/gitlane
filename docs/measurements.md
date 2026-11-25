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

Date: 2026-11-25. Git sha of the first ("before fix") measurements: db59e24 (generator/script changes at ae0964a plus these docs); the "after fix" runs are at a66ea82 (see the Fix round 1 section). Release build: `pnpm tauri build`, which compiled `target/release/gitlane` but then failed in the unrelated DMG step (Finder AppleScript timeout); the measured binary is that release executable (no bundle). Settle 60 s, fresh `GITLANE_DATA_DIR` per run, three runs per repo. Sizes are MiB. `first_paint` is the `GITLANE_PERF first_paint=<ms>` line the app printed.

The 100k fixture `~/code/.gitlane-fixtures/synthetic-100k` was regenerated with the updated generator (default options, `commits=100000`, `merges=35000`, 600 remote branches).

### Before fix: Gitlane on `~/code/team-repo`

| run | WebContent | gitlane | GPU | Networking | TOTAL | PEAK TOTAL | first_paint |
|-----|-----------|---------|-----|------------|-------|------------|-------------|
| 1 | 83.5 (peak 151.5) | 26.0 (28.2) | 15.2 (81.7) | 6.2 (7.5) | **130.9** | 268.9 | 170 ms |
| 2 | 81.8 (112.2) | 25.9 (28.5) | 14.3 (83.5) | 5.5 (7.6) | **127.4** | 231.9 | 137 ms |
| 3 | 82.5 (131.8) | 25.9 (28.4) | 14.0 (80.9) | 5.5 (7.4) | **127.9** | 248.5 | 132 ms |

### Before fix: Gitlane on `synthetic-100k`

| run | WebContent | gitlane | GPU | Networking | TOTAL | PEAK TOTAL | first_paint |
|-----|-----------|---------|-----|------------|-------|------------|-------------|
| 1 | 81.0 (peak 129.9) | 41.5 (54.4) | 15.3 (81.6) | 6.5 (7.5) | **144.2** | 273.3 | 1007 ms |
| 2 | 78.5 (129.7) | 40.4 (54.8) | 14.4 (80.8) | 5.4 (7.3) | **138.8** | 272.5 | 1033 ms |
| 3 | 81.1 (129.7) | 40.8 (53.7) | 16.1 (80.8) | 6.2 (7.3) | **144.2** | 271.5 | 927 ms |

### Core perf tests (`cargo test -p gitlane-core --release -- --ignored`)

| test | result |
|------|--------|
| `layout::tests::perf_100k_rows` | 8.5 ms (885,720 segments, width 18) |
| `index::tests::perf_synthetic_100k` | load 1008 ms on the first run (cold; it tripped the 700 ms assertion, since fixed by an untimed warm-up load), then 223.7 ms and 221.3 ms warm; 100,000 commits, 662 refs, 7.4 MiB heap |
| `view::tests::perf_synthetic_100k` | build unfiltered 4.8 ms, solo main 4.4 ms, rows(0,200) 0.03 ms |
| `refs::tests::team_repo_side_panel` | 215.8 ms (44 local, 546 remote, 29 stashes, 1 worktree) |

### GitKraken

Measured while it was already running (9 processes): TOTAL **1193 MiB**, PEAK TOTAL 2213.7 MiB (largest: a Renderer at 729.8 MiB). Which repos it had open is unknown (could not be checked), so this is **not** a verified like-for-like figure; re-measure with only team-repo open. For reference, Gitlane's worst team-repo TOTAL (130.9) is 11.0% of this figure.

### Target check (before fix)

| target | result |
|--------|--------|
| first paint < 500 ms on team-repo | PASS, worst 170 ms |
| first paint < 1 s on 100k | **FAIL**: 1007 and 1033 ms (run 3: 927 ms) |
| idle TOTAL <= 300 MiB | PASS, worst 144.2 MiB |
| <= 1/3 of GitKraken | pending (indicative 11%) |

### Fix round 1: cold first paint on 100k

Root cause (measured with temporary timers, since removed). first_paint was bimodal: about 285 ms when the repo files were in the OS page cache, about 1000 ms after the machine had been idle for a minute or more (every settle-60 run was cold; back-to-back short runs were warm). The 700 ms difference was entirely inside `CommitIndex::load`; the side panel (32 ms), the watcher start (about 12 ms), view build (5 ms) and IPC/render (about 40 ms) were not involved.

| step (100k, cold) | before | after |
|---|---|---|
| open repo | 1 ms | 1 ms |
| prefetch packs (new) | - | 42-54 ms |
| collect tips | 318 ms | 40-48 ms |
| walk | 687 ms | 217-223 ms |
| build | 6 ms | 6 ms |
| graph_open total | 1033 ms | 334-341 ms |
| first_paint | 988-1047 ms | 376-388 ms |

Fix: `prefetch_packs` in `crates/gitlane-core/src/index.rs` reads the repo's pack files (.idx/.pack, at most 512 MiB in total) sequentially before the walk, so the walk finds them in the page cache instead of faulting them in page by page. Best effort; read errors are ignored. The perf test now does one untimed warm-up load, so it guards the warm in-process cost; cold first paint is guarded by these app measurements.

Final measurements (release build `pnpm tauri build --no-bundle`, settle 60 s, sha: a66ea82; the binary was built from the working tree just before that commit, whose code is identical (the commit only adds docs and the report on top)):

| repo / run | WebContent | gitlane | GPU | Networking | TOTAL | PEAK TOTAL | first_paint |
|---|---|---|---|---|---|---|---|
| team-repo 1 | 82.2 (112.1) | 26.0 (28.7) | 13.8 (79.0) | 6.0 (7.6) | **128.0** | 227.5 | 168 ms |
| team-repo 2 | 84.1 (130.5) | 26.1 (28.4) | 15.0 (78.9) | 6.3 (7.4) | **131.5** | 245.1 | 147 ms |
| team-repo 3 | 83.2 (131.2) | 26.0 (27.9) | 9.7 (82.8) | 6.4 (7.7) | **125.2** | 249.6 | 171 ms |
| 100k 1 | 81.1 (132.6) | 40.4 (56.8) | 16.0 (87.4) | 6.2 (7.7) | **143.7** | 284.5 | 437 ms |
| 100k 2 | 81.3 (131.6) | 40.5 (57.6) | 15.5 (78.7) | 6.3 (7.4) + 5.4 (6.9) (two processes) | **149.0** | 282.3 | 360 ms |
| 100k 3 | 81.3 (132.8) | 42.6 (55.1) | 15.8 (90.3) | 6.5 (7.7) | **146.1** | 286.0 | 372 ms |

Raw output of 100k run 2 (the one with two Networking processes):

```
26712   com.apple.WebKit.WebContent                           81.3     131.6
26709   gitlane                                               40.5      57.6
26710   com.apple.WebKit.GPU                                  15.5      78.7
26711   com.apple.WebKit.Networking                            6.3       7.4
27537   com.apple.WebKit.Networking                            5.4       6.9
TOTAL 149 MiB (5 processes)
PEAK TOTAL 282.3 MiB
```

(An intermediate run of the unfixed build, settle 60, gave 918, 944 and 1035 ms on 100k, confirming the miss was reproducible.)

| target | result |
|--------|--------|
| first paint < 500 ms on team-repo | PASS, worst 171 ms |
| first paint < 1 s on 100k | PASS, worst 437 ms |
| idle TOTAL <= 300 MiB | PASS, worst 149.0 MiB |
| <= 1/3 of GitKraken | pending a like-for-like GitKraken run (indicative: 149.0 / 1193 = 12.5%) |

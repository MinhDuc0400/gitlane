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

## Phase 2

Date: 2026-11-25. Git sha: 49b9352 (the perf hook and script changes; the measured binary is the release build of exactly that commit, `pnpm tauri build --no-bundle`, executable `target/release/gitlane`, no bundle). Settle 60 s for idle runs; peak runs have no settle and are timed by the app's `diff_open` / `diff_closed` lines. Every run uses a fresh `GITLANE_DATA_DIR` and `GITLANE_NO_AUTOFETCH=1` (the script sets both), so nothing was ever fetched into `~/code/team-repo`. Sizes are MiB, per-process footprint with the process's peak in brackets. Raw script output for every run is in [`measurements-phase2-raw.txt`](measurements-phase2-raw.txt). Because of `GITLANE_NO_AUTOFETCH=1`, every idle number here is without background fetch: the default configuration (a fetch plus a refresh every minute) is unmeasured.

Peak diff: commit `2639c0785016039ff723dcc5d94c6a7bed94e534` ("add account verify event action."), the largest `package-lock.json` change of team-repo's last 30 commits (+22,214 / -51 lines). The app opens it 5 s after the repo shows (forced past the size cap), reports `diff_open` once the diff data has loaded, and closes it 30 s later. The 5 s timer starts when the repo appears, not at the graph's first paint (the first paint follows within about 0.5 s).

### Idle: Gitlane on `~/code/team-repo`

| run | WebContent | gitlane | GPU | Networking | TOTAL | PEAK TOTAL | first_paint |
|---|---|---|---|---|---|---|---|
| warm-up / first launch after build | 83.2 (125.0) | 26.6 (28.5) | 15.3 (77.3) | 6.8 (8.1) | 131.9 | 238.9 | 214 ms |
| 1 | 134.1 (371.8) | 27.6 (30.1) | 35.6 (96.0) | 6.4 (8.0) | **203.7** | 505.9 | 206 ms, then 99 ms (second line) |
| 2 | 82.8 (129.9) | 25.9 (29.0) | 15.3 (80.3) | 6.2 (7.7) | **130.1** | 247.0 | 231 ms |
| 3 | 82.8 (129.7) | 27.5 (29.9) | 15.1 (77.9) | 6.5 (7.3) | **131.9** | 244.8 | 200 ms |

The warm-up row is the first launch of the measured batch and is kept separate; the targets apply to runs 1-3.

### Idle: Gitlane on `synthetic-100k`

| run | WebContent | gitlane | GPU | Networking | TOTAL | PEAK TOTAL | first_paint |
|---|---|---|---|---|---|---|---|
| 1 | 80.9 (132.4) | 41.6 (53.5) | 16.6 (81.3) | 6.8 (8.2) | **145.8** | 275.4 | 526 ms |
| 2 | 80.8 (109.8) | 40.6 (54.2) | 16.2 (82.0) | 6.7 (7.9) | **144.3** | 253.8 | 503 ms |
| 3 | 80.2 (147.1) | 41.1 (56.8) | 16.5 (84.3) | 6.5 (7.4) | **144.3** | 295.6 | 502 ms |

(Phase 1's last fix gave 360-437 ms here; this is about 100 ms slower, still under the 1 s target. Not investigated.)

### Peak: team-repo with the `package-lock.json` diff open

Sample A is 20 s after `diff_open`; sample B is 60 s after `diff_closed`.

| run | sample | WebContent | gitlane | GPU | Networking | TOTAL | PEAK TOTAL |
|---|---|---|---|---|---|---|---|
| 1 | A | 103.0 (184.3) | 26.6 (36.3) | 9.8 (87.3) | 6.6 (8.0) | **146.0** | 315.8 |
| 1 | B | 101.5 (184.3) | 26.6 (36.3) | 12.2 (87.3) | 6.6 (8.0) | **146.9** | 315.8 |
| 2 | A | 105.1 (180.7) | 26.5 (36.2) | 16.7 (82.5) | 6.8 (8.5) | **155.0** | 307.8 |
| 2 | B | 101.4 (180.7) | 26.5 (36.2) | 17.0 (82.5) | 6.7 (8.5) | **151.7** | 307.8 |
| 3 | A | 100.6 (171.1) | 35.4 (38.0) | 14.5 (83.0) | 5.9 (7.6) | **156.4** | 299.7 |
| 3 | B | 99.9 (171.1) | 35.5 (38.0) | 16.7 (83.0) | 6.6 (7.6) | **158.8** | 299.7 |

`diff_open` (time from opening the diff to its data being loaded): 64, 68 and 59 ms; first_paint 270, 212 and 204 ms; `diff_closed` was reported in every run. Opening the 22k-line diff costs only about 20 MiB in WebContent (the diff view is virtualized). The check measures memory, not what is drawn; whether the diff looks right is on the owner checklist.

### GitKraken (read-only)

`node scripts/measure-memory.mjs gitkraken` while GitKraken was already running (9 processes): TOTAL **1323.3 MiB**, PEAK TOTAL 2213.7 MiB (largest: a Renderer at 823.6). Which repos it had open could not be seen, so this is **like-for-like unverified (owner to confirm only team-repo open)**. Against it, Gitlane's worst measured team-repo idle run (203.7) is 15.4% and its worst peak sample (158.8) is 12.0%.

### First-launch investigation (intermittent high idle memory)

Question: the first launch after the build measured TOTAL 359.6 MiB (WebContent 240.0, GPU 84.0). Does it reproduce after clearing the app's own caches (`~/Library/Caches/dev.gitlane.app`, `~/Library/Caches/gitlane`, `~/Library/WebKit/dev.gitlane.app`, `~/Library/WebKit/gitlane`; only those four were deleted), and does it drop by 120 s? Each launch: team-repo, caches cleared first.

| launch | settle | WebContent | GPU | gitlane | TOTAL | PEAK TOTAL | first_paint lines |
|---|---|---|---|---|---|---|---|
| first after build (no cache clear) | 60 s | 240.0 (240.1) | 84.0 (96.5) | 28.9 | **359.6** | 374.9 | 279 |
| same binary, next launch | 60 s | 81.8 (153.1) | 9.8 (81.9) | 26.1 | 124.6 | 271.5 | 241 |
| cycle 1, cleared | 60 s | 148.8 (239.2) | 27.7 (88.3) | 29.4 | 212.5 | 365.0 | 212, then 102 |
| cycle 1, cleared | 120 s | 128.2 (**1154.8**) | 19.2 (101.1) | 28.1 | 182.0 | 1292.4 | 194 |
| cycle 2, cleared | 60 s | 82.1 (138.0) | 9.9 (85.4) | 27.1 | 125.4 | 261.1 | 259 |
| cycle 2, cleared | 120 s | 208.9 (250.6) | 81.8 (88.9) | 28.9 | **326.1** | 376.5 | 201 |

Findings:
- It is **not tied to the first launch or to cleared caches**: the warm-up (first launch of the batch, no clear) was normal (131.9) and a cache-cleared launch was normal too (125.4). Across all 10 completed team-repo idle launches in this phase (359.6, 124.6, 212.5, 182.0, 125.4, 326.1, warm-up 131.9, 203.7, 130.1, 131.9), 5 were normal (about 125-132) and 5 were high (182-360); 2 of 10 exceeded 300 MiB (359.6 and 326.1).
- The growth is in WebContent (82 -> 128-240 MiB, with a one-off peak of 1154.8) and GPU (10-15 -> 20-84 MiB). The gitlane process and Networking stay flat.
- It does **not drop back by 120 s**: the 326.1 sample was taken at 120 s and still had WebContent 208.9 and GPU 81.8.
- In two of the high runs (203.7 and 212.5) the app printed a **second `first_paint` line** (about 100 ms), meaning the graph was opened a second time during the settle. The other high runs had a single line, so this is not the whole story.
- Not root-caused. Phase 1's runs (nine launches, all 125-149 MiB) never showed it, so it is probably new in Phase 2 (extra refreshes from the watcher / working-status path are the first suspect). The three measured runs of each kind all met the targets, but the idle target is **not met reliably**: about half of the launches are high, and 2 of 10 exceeded 300 MiB.
- **Open.** The owner chose not to investigate the high idle memory further in Phase 2; it remains an open issue.

### Target check

| target | result |
|---|---|
| idle TOTAL <= 300 MiB, team-repo, every measured run | PASS (measured) / FAIL (intermittent): worst 203.7 in the three measured runs; exceeded in 2 of 10 launches (359.6, 326.1), see investigation |
| idle TOTAL <= 300 MiB, synthetic-100k | PASS, worst 145.8 |
| first paint < 500 ms on team-repo / < 1 s on 100k | PASS, worst 231 ms (measured runs) / 526 ms |
| sample A (diff open) <= 450 MiB | PASS, worst 156.4 |
| sample B (60 s after close) <= 300 MiB | PASS, worst 158.8 |
| <= 1/3 of GitKraken | PASS on paper (worst 15.4%), like-for-like unverified |

## Phase 2: owner checks (real app)

Run on a **throwaway clone** of team-repo with a local bare remote (never `~/code/team-repo`):
`git clone --bare ~/code/team-repo /tmp/team-repo-remote.git; git clone ~/code/team-repo /tmp/team-repo-work; git -C /tmp/team-repo-work remote set-url origin /tmp/team-repo-remote.git`; launch with a fresh `GITLANE_DATA_DIR` and open only `/tmp/team-repo-work`. Check each result against `git` in a terminal.

Known issue to look at first: **intermittent high idle memory** (see the first-launch investigation: about half of launches sit at 180-360 MiB with WebContent and GPU grown, sometimes with a second `first_paint`). Watch Activity Monitor on a few fresh launches and say whether you see it.

Working copy and staging
- [ ] Edit a file in an editor: the WIP row label updates within about 1 s ("1 change", singular).
- [ ] Stage and unstage whole files; discard a file and Discard all (each confirms).
- [ ] Open a file with three hunks. Stage hunk 2, then compare `git diff --cached`. Click two gutters and shift-click a range, Stage N lines, compare `git diff --cached`. On the Staged side select one line and Unstage 1 line. Discard hunk confirms (Cancel leaves the file).
- [ ] Edit the file in an editor between showing the diff and clicking Stage: git's stale error shows in the banner and the diff reloads.
- [ ] Split mode with a 300-character line wraps inside its column (Phase 5; it no longer scrolls sideways), and the two sides of each row stay level. With a diff open, Cmd+F does nothing to the graph; after closing the diff, Cmd+F opens the find bar.
- [ ] Open the `package-lock.json` diff of the peak commit from the details panel (Load anyway): scrolling is smooth and the memory stays near the numbers above.

Commit, amend, hooks
- [ ] Commit with a `pre-commit` hook that prints and sleeps 5 s: output streams into the panel while the graph still scrolls; Cancel works.
- [ ] Amend a commit (message and content).

Remotes
- [ ] Push a new branch: the toast says it was pushed to origin and set as upstream.
- [ ] Commit in the bare remote from a second clone, Fetch, then Pull in each mode (repo default, merge, rebase, fast-forward only) on diverged history; check the graph each time.
- [ ] Push while the remote is ahead: "Pull first" toast. After an amend, push again: "Push was rejected" with Force push..., the confirm, then it succeeds (also through the menu's Force push with lease).
- [ ] Auto-fetch: leave the app idle for 2 minutes: background fetches appear in the log with no panel, and the scroll position and selection stay put. Switch Auto-fetch to Off and the fetches stop. With origin pointed at a missing path the Fetch button shows a red dot with the error; restoring the path clears it after the next fetch.
- [ ] Fetch with `core.sshCommand="sleep 30 #"` on an ssh URL, then Cancel: "Cancelled" within about 1 s and no banner.
- [ ] A passphrase-protected key without an agent: the error shows git's message plus the terminal hint.
- [ ] Launch with `GITLANE_NO_AUTOFETCH=1`: no background fetches, a manual Fetch still works.

Branches, stashes, tags
- [ ] Checkout, create, rename, delete branches. Delete an unmerged branch: first confirm, then the "not fully merged" second confirm. Delete a remote branch confirms.
- [ ] Double-click a remote branch: a tracking branch is created and checked out; double-click another whose local branch exists: the existing one is reused.
- [ ] Right-click menus on every row kind; the Branch prompt works with Esc, Enter and a Vietnamese IME (Enter while composing does not submit).
- [ ] Stash with an untracked file, then Pop: the file returns; Pop is disabled with no stash. Stash drop confirms.
- [ ] Create and delete tags (delete confirms).
- [ ] Solo/Hide, including double-clicking them: never checks anything out.

Commit menu and restore
- [ ] Each commit-menu item: checkout, create branch here, cherry-pick, revert, reset soft/mixed/hard, create patch (save dialog), Copy SHA.
- [ ] Reset hard two commits back (confirms), then "Restore previous state" from the toast and from the commit menu. Cherry-pick a commit, then restore.
- [ ] In a terminal, start `git rebase -i` that stops on a conflict: the banner shows the step counts. Resolve in an editor and press Continue; start another and press Abort (confirms).

Phase 1 checks still pending (from the carry-forward file)
- [ ] On team-repo and the 100k repo: lanes at merges, smooth end-to-end scroll, Cmd+F, native menus, clipboard copy, console free of CSP errors, details and diffs (unified/split, ignore whitespace, merge parent, Load anyway), Esc keeps the scroll position, solo/hide, a live refresh keeps your place.
- [ ] Like-for-like GitKraken memory: only team-repo open in GitKraken, settled 60 s, then `node scripts/measure-memory.mjs gitkraken`. Gitlane's worst measured idle is 203.7 MiB, so GitKraken must be at least about 611 MiB for the one-third target.

## Phase 3 owner checklist

Run on a **throwaway clone** of team-repo with a local bare remote, set up as in the Phase 2 section (never `~/code/team-repo`), in the built app with a fresh `GITLANE_DATA_DIR`. Create a `feature` branch with a few messy commits (`wip`, `fixup! ...`, a typo, an experiment and its revert), push it with `-u`, and add a commit to `main` from a second clone. Check each result against `git log --graph` in a terminal.

Memory was not re-measured in Phase 3 (builder call 10); the intermittent idle-memory issue stays on the backlog.

Tidy-up through the UI
- [ ] Fetch, then with `feature` checked out drag `feature` onto `origin/main` in the side panel and choose *Rebase feature onto origin/main* (or use *Rebase feature onto this commit* in the commit menu on `origin/main`'s tip): the graph shows `feature` on top of `origin/main`, and the toast says "Rebased feature onto origin/main." and offers Restore.
- [ ] Commit menu, "Interactive rebase of the N children": the editor opens with the newest commit at the top. Drag rows to reorder; Squash and Fixup combine a row into the one below it; a group with a Squash shows one combined-message box.
- [ ] Reword a row in the editor and fill in a Squash combined message: after Start the new messages match `git log`.
- [ ] Drop the experiment and its revert in the editor, then run the rebase: both are gone and the files match `git diff` against the old tip minus those two commits.
- [ ] Commit menu: Edit message, Move up / Move down, and Drop commit. Drop asks for confirmation first (Cancel leaves the history alone). Disabled items are followed by a one-line reason (`⚠ ...`), once per reason.
- [ ] On a merge commit in the range, and on a detached HEAD, the rewrite items are disabled with the reason; nothing is silently flattened.
- [ ] With a tracked file modified, start a rebase: the app asks to stash during the rebase and re-apply afterwards. Yes re-applies the change; No cancels and changes nothing.
- [ ] Make a rebase stop on a conflict: the banner shows the step counts. Resolve in an editor and press Continue from the banner: the rebase finishes and reworded messages are kept. Start another and Abort.
- [ ] Force push with lease: the toast reports success and `git ls-remote` shows the rewritten `feature`. Restore ("Restore previous state") after a rewrite puts the branch back.

Drag and drop (real webview; `dragDropEnabled` is `false` in `tauri.conf.json`, so the webview's own HTML5 drag must work)
- [ ] In the rebase editor, drag a row up and down with the mouse: the row moves and the drop position is clear.
- [ ] In the side panel, drag a branch onto the checked-out branch: the menu offers "Merge `<source>` into `<current>`", and Merge makes a merge commit. Try a local and a remote row.
- [ ] Drag the checked-out branch onto another branch: the menu offers "Rebase `<current>` onto `<target>`". Between two other branches, one disabled line asks to check one of them out.

## Phase 4 owner checklist

Run on a **throwaway clone** of team-repo with a local bare remote, set up as in the Phase 2 section (never `~/code/team-repo`), in the built app with a fresh `GITLANE_DATA_DIR`. Make conflicts with two branches that change the same lines, and check each result against `git status` and `git log --graph` in a terminal.

Memory is measured here by the owner, not automated (builder call 9).

Conflict editor
- [ ] Merge a branch that conflicts: the banner shows the merge and the conflict list shows the file. Open it: three panes (Ours | Theirs | Output). Put the cursor in a block and use Take ours, Take theirs and Take both; Previous / Next move between blocks. Mark resolved stages the file (it leaves the list). Continue from the banner makes the merge commit.
- [ ] Mark resolved with a marker still in the output: the file is not changed and the message is "The file still has conflict markers; nothing was changed."
- [ ] Start an interactive rebase from the Gitlane rebase editor that stops on a conflict: resolve it in the conflict editor, Continue from the banner, and the rebase finishes with the toast offering Restore.
- [ ] Pop a stash that conflicts: there is no banner (no operation is in progress), git's conflict text is shown, the conflict list still works, and after Mark resolved the stash is still listed (pop keeps it on conflict).
- [ ] A binary file conflict: the pick-a-side panel opens instead of the text editor. Keep ours / Keep theirs writes that side.
- [ ] Modified-vs-deleted: the pick-a-side panel offers keep / delete. Delete asks for confirmation first (Cancel leaves the file in conflict).
- [ ] A file with CRLF line endings: the output keeps CRLF after Take ours/theirs and Mark resolved (`git diff --cached` shows no line-ending churn).
- [ ] Drag and drop plays no part in this phase; nothing to check.

Memory
- [ ] With the conflict editor open on a large file, run `pnpm measure` and record the peak; target ≤ 450 MB; back under 300 MB idle within a minute of closing.

## Phase 5: idle memory investigation

Date: 2026-11-28. Builder call 3 (time-boxed). Question: are the intermittent high idle runs of Phase 2 (5 of 10 launches at 182-360 MiB) caused by the graph being opened twice ("the graph sometimes opens twice", the second `first_paint` line above)?

Method: as in Phase 2. Release build (`pnpm tauri build --no-bundle`, executable `target/release/gitlane`, no bundle) of HEAD **11c1004** plus temporary counters only (removed afterwards; no code change was committed): an `eprintln!` with a timestamp and a running count in the `graph_open` command, one in the `repo-changed` emitter, and `GITLANE_PERF TMPDBG_*` lines at the three frontend callers of `graphOpen` (the pane's open effect, `resync`, and `useLiveRefresh`). `node scripts/measure-memory.mjs gitlane --binary <copy of that binary> --repo <clone> --settle 60`, 10 consecutive launches, fresh `GITLANE_DATA_DIR` and `GITLANE_NO_AUTOFETCH=1` each run. The repo is a **throwaway clone** of team-repo in a scratch directory (`git clone ~/code/team-repo`), not `~/code/team-repo`; one tab. Sizes are MiB, per-process footprint with the process's peak in brackets.

| run | WebContent | gitlane | GPU | Networking | TOTAL | PEAK TOTAL | first_paint | graph_open calls |
|---|---|---|---|---|---|---|---|---|
| 1 | 91.2 (164.3) | 25.7 (26.8) | 17.5 (88.1) | 6.5 (7.5) | **140.9** | 286.8 | 158 ms | 1 |
| 2 | 76.4 (134.4) | 25.8 (28.6) | 9.9 (87.4) | 6.8 (8.2) | **118.9** | 258.5 | 163 ms | 1 |
| 3 | 77.1 (137.4) | 25.5 (28.4) | 16.7 (86.9) | 6.6 (7.7) | **125.9** | 260.4 | 145 ms | 1 |
| 4 | 77.2 (153.3) | 25.6 (28.6) | 16.5 (91.6) | 6.7 (7.9) | **126.0** | 281.3 | 154 ms | 1 |
| 5 | 77.4 (175.5) | 25.2 (28.3) | 17.3 (96.1) | 6.9 (7.8) | **126.9** | 307.8 | 228 ms | 1 |
| 6 | 77.4 (153.2) | 25.6 (27.4) | 15.7 (78.2) | 6.4 (7.3) | **125.1** | 266.1 | 159 ms | 1 |
| 7 | 77.7 (141.0) | 25.2 (28.3) | 17.0 (87.8) | 6.7 (8.0) | **126.6** | 265.1 | 150 ms | 1 |
| 8 | 77.9 (150.8) | 25.1 (28.2) | 16.3 (83.0) | 6.7 (8.0) | **126.0** | 270.0 | 166 ms | 1 |
| 9 | 77.6 (139.7) | 27.4 (28.8) | 17.1 (91.8) | 6.3 (7.4) | **128.3** | 267.7 | 150 ms | 1 |
| 10 | 92.4 (203.6) | 28.9 (29.1) | 28.1 (87.4) | 6.7 (7.7) | **156.1** | 327.8 | 153 ms | 1 |

Median TOTAL 126.3, worst 156.1, best 118.9. Every run had exactly one `graph_open` call, from the pane's open effect (one `TMPDBG_open_effect` line), one `first_paint` line, no `repo-changed` event, no `resync` and no live refresh during the 60 s settle.

Findings:
- **Hypothesis rejected**: the graph was opened once per tab on every launch. (A second `first_paint` line can only come from the open effect running again, which the counter would have shown; it never did.)
- **The high runs did not reproduce**: 0 of 10 launches over 300 MiB, 0 over 160. Runs 1 and 10 are the highest (140.9, 156.1), with WebContent at about 92 instead of 77 and, in run 10, GPU at 28; the rest sit at 119-128.
- **Cause: not found.** The conditions differ from Phase 2 in one known way: Phase 2 measured `~/code/team-repo` itself, which the owner uses (590+ refs, 29 stashes, a worktree, and other tools touching it), while this clone has 46 refs, no stashes and no other writers. A ref change from another tool would fire `repo-changed` and a live refresh in `~/code/team-repo`; this was not tested because the task may not read `~/code/team-repo` directly. The next step, if the owner wants one, is to repeat these 10 launches on `~/code/team-repo` with the same counters (read only) and see whether the high runs come with `repo-changed` events.
- The idle target stays **open as a known issue**: met on every run here, unverified on the owner's real `~/code/team-repo`.

## Phase 5

Date: 2026-11-28. Git sha: e1a1a91 (release build of exactly that commit, `pnpm tauri build --no-bundle`, executable `target/release/gitlane`, copied to the scratch directory before measuring). Method as in Phase 2: `node scripts/measure-memory.mjs gitlane`, fresh `GITLANE_DATA_DIR` and `GITLANE_NO_AUTOFETCH=1` per launch (so these are without background fetch). The team-repo repo is a **throwaway clone** (`git clone ~/code/team-repo` into the scratch directory); `~/code/team-repo` itself was not measured or written. The 100k repo is `~/code/.gitlane-fixtures/synthetic-100k`. One tab. Sizes are MiB, per-process footprint with the process's peak in brackets. Raw script output is not kept in the repo; the tables below carry it.

### Idle: Gitlane on a clone of team-repo (10 launches, settle 60 s)

| run | WebContent | gitlane | GPU | Networking | TOTAL | PEAK TOTAL | first_paint |
|---|---|---|---|---|---|---|---|
| 1 | 77.5 (171.6) | 27.8 (28.2) | 16.1 (81.9) | 6.6 (7.2) | **128.0** | 288.9 | 148 ms |
| 2 | 77.6 (156.3) | 27.4 (28.0) | 16.9 (90.5) | 6.2 (7.0) | **127.3** | 281.8 | 150 ms |
| 3 | 77.3 (136.7) | 26.4 (27.3) | 15.6 (79.5) | 6.3 (7.0) | **126.6** | 251.2 | 154 ms |
| 4 | 77.1 (134.1) | 26.5 (28.0) | 16.2 (87.3) | 6.5 (7.2) | **125.3** | 257.8 | 161 ms |
| 5 | 77.0 (135.5) | 25.5 (29.1) | 16.5 (84.3) | 6.4 (7.2) | **125.3** | 255.6 | 158 ms |
| 6 | 76.6 (135.0) | 25.4 (28.6) | 9.9 (95.0) | 6.4 (7.2) | **118.2** | 264.6 | 160 ms |
| 7 | 76.5 (134.7) | 26.0 (28.4) | 15.6 (80.7) | 6.3 (7.8) | **124.5** | 252.3 | 149 ms |
| 8 | 154.8 (278.0) | 25.3 (27.4) | 88.9 (89.0) | 6.5 (7.1) | **276.2** | 402.5 | 154 ms |
| 9 | 77.6 (135.1) | 26.0 (27.2) | 16.5 (87.3) | 6.7 (8.5) | **126.8** | 258.1 | 157 ms |
| 10 | 78.0 (143.4) | 26.0 (29.0) | 17.1 (87.9) | 6.9 (8.4) | **128.3** | 267.1 | 179 ms |

Median TOTAL **126.7**, worst **276.2** (run 8), best 118.2. Nine of ten runs sit at 118-128. Run 8 is the intermittent high mode seen in Phase 2 (WebContent about 155 instead of 77, GPU 89 instead of 16): it reappeared, on a clone with one tab and no other writers, though smaller than Phase 2's worst (359.6). It is below 300 here, so the target is met on every run measured, but the cause is still not found (see "Phase 5: idle memory investigation" above, where 10 launches of a build with counters showed no high run).

### Idle: Gitlane on `synthetic-100k` (3 launches, settle 20 s)

| run | WebContent | gitlane | GPU | Networking | TOTAL | PEAK TOTAL | first_paint |
|---|---|---|---|---|---|---|---|
| 1 | 81.5 (146.5) | 46.6 (57.2) | 15.9 (82.4) | 6.7 (7.5) | **150.7** | 293.5 | 540 ms |
| 2 | 81.8 (150.5) | 40.7 (57.2) | 16.6 (87.7) | 6.8 (8.0) | **145.9** | 303.4 | 530 ms |
| 3 | 82.5 (148.1) | 55.0 (55.7) | 16.5 (92.8) | 6.6 (7.8) | **160.6** | 304.4 | 537 ms |

The settle was shortened to 20 s here because this repo was only needed for first paint; idle on it is a sanity figure, not a target measurement.

### Peak: clone of team-repo with the `package-lock.json` diff open (3 runs)

Commit `2639c0785016039ff723dcc5d94c6a7bed94e534` (the Phase 2 peak commit, +22,214 / -51 lines). Sample A is 20 s after `diff_open`; sample B is 60 s after `diff_closed`.

| run | sample | WebContent | gitlane | GPU | Networking | TOTAL | PEAK TOTAL |
|---|---|---|---|---|---|---|---|
| 1 | A | 93.4 (172.5) | 34.1 (36.7) | 16.4 (87.7) | 6.5 (7.6) | **150.3** | 304.5 |
| 1 | B | 90.8 (172.5) | 26.5 (36.7) | 17.0 (87.7) | 6.5 (7.6) | **140.8** | 304.5 |
| 2 | A | 119.7 (168.7) | 26.1 (35.2) | 80.7 (85.7) | 6.6 (7.6) | **233.1** | 297.1 |
| 2 | B | 95.5 (168.7) | 26.1 (35.2) | 17.6 (85.7) | 6.5 (7.6) | **145.7** | 297.1 |
| 3 | A | 94.7 (174.5) | 26.3 (35.8) | 17.1 (90.3) | 6.2 (7.5) | **144.3** | 308.0 |
| 3 | B | 90.1 (174.5) | 26.4 (35.8) | 17.5 (90.3) | 6.4 (7.5) | **140.3** | 308.0 |

`diff_open`: 44, 85 and 51 ms; first_paint 201, 167 and 171 ms; `diff_closed` was reported in every run. Run 2 sample A shows the same GPU jump (80.7) as the idle high runs; it was back to 17.6 at sample B. The check measures memory, not what is drawn; the large-diff look is on the Phase 2 owner checklist.

### GitKraken

**Not measured by Claude.** `node scripts/measure-memory.mjs gitkraken` reads GitKraken's processes and GitKraken belongs to the owner (builder call 6); it is the first item of the owner checklist below. The "at most one third of GitKraken" half of the idle target is therefore unverified; the earlier read-only figure (1323.3 MiB, repos open unknown) is in the Phase 2 section.

### Target check

Measured at e1a1a91, before the split wrap (Task 9) and the branch folders (Task 10); the owner checklist's idle and peak items cover the re-measure on the final build.

| target | result |
|---|---|
| idle <= 300 MiB, team-repo clone, every one of 10 launches | PASS: median 126.7, worst 276.2. One of ten launches was in the high mode (276.2); the intermittent issue is not root-caused and the margin on that run is 24 MiB |
| idle <= 300 MiB, synthetic-100k | PASS, worst 160.6 (settle 20 s) |
| peak <= 450 MiB (diff open) | PASS, worst sample A 233.1 (worst PEAK TOTAL, an upper bound, 308.0) |
| back under idle target within a minute of closing | PASS, worst sample B 145.7 |
| first paint < 500 ms, team-repo clone | PASS, worst 179 ms (idle runs), 201 ms (peak runs, which load a diff afterwards) |
| first paint < 1 s, synthetic-100k | PASS, 530-540 ms (Phase 2: 502-526 ms) |
| idle <= 1/3 of GitKraken | **Not measured** (owner checklist) |

Not tested: the conflict editor open on a large file (the spec's other peak condition; Phase 4 left it as an owner item), the default configuration with background fetch on, and the owner's real `~/code/team-repo`.

## Phase 5 owner checklist

Gitlane is the app under test; GitKraken and `~/code/team-repo` belong to the owner, so nothing here was run by Claude.

- [ ] **GitKraken comparison.** With only team-repo open in GitKraken, idle for 60 s, run `node scripts/measure-memory.mjs gitkraken` and record the TOTAL here: ______ MiB. Then Gitlane's idle median (126.7 on the clone) against it: the target is Gitlane at most one third of GitKraken's figure and at most 300 MiB. Record PASS or FAIL.
- [ ] **A normal working day in Gitlane instead of GitKraken.** Commit, fetch, push, create and switch branches, stash and pop, a rebase, and a conflict. Write every rough edge below (what you did, what you expected, what happened):
  - ______
- [ ] **Each shortcut in the help overlay (open it with ⌘/).** Try each in the built app; a shortcut must do its action, must be ignored while typing in a field (except the ⌘ ones), and must not fire for an action that is disabled in the UI:
  - [ ] ⌘/ opens and closes the overlay, and the overlay lists every row below
  - [ ] ⌘F find commits
  - [ ] ⌘R reload the tab
  - [ ] ⌘⇧F fetch
  - [ ] ⌘⇧L pull (repo default mode)
  - [ ] ⌘⇧P push
  - [ ] ⌘B new branch
  - [ ] ⌘⇧S stash changes
  - [ ] ⌘W close tab. ⌘W closes the tab, not the window (check in the built app: preventDefault must stop the default menu). With an op running in the tab it asks first.
  - [ ] Esc closes the open diff view and the conflict view
  - [ ] ⌘⏎ commits from the commit box
  - [ ] With a toolbar button disabled (for example while an op runs in this tab), its shortcut does nothing
- [ ] **Idle memory on the real repo, read-only.** With only `~/code/team-repo` open in Gitlane (it is never written to: auto-fetch is off for the measuring script), run `node scripts/measure-memory.mjs gitlane --binary target/release/gitlane --repo ~/code/team-repo --settle 60` several times and record each TOTAL: ______. Phase 2's high runs (182-360 MiB) happened on the real repo and the Phase 5 clone showed one high run in 10 (276.2), so note any run above 160 and whether the app printed a second `first_paint` line. If the high runs come with `repo-changed` events, that is the lead the investigation section describes.
- [ ] **Split diff wrapping (Task 9).** Each split row's height is estimated from the text width and the column width in characters; check the estimate in the real app:
  - [ ] **Peak with split mode and a resize.** Open the `package-lock.json` diff in split mode, drag the window narrower and wider a few times, and run the peak measurement as above: ______ MiB (target 450, back under idle within a minute of closing). The per-row offsets array and the per-line width cache are new memory.
  - [ ] **Classic scrollbars.** Set System Settings, Appearance, Show scroll bars to Always, open a long diff in split mode and resize the window: the rows must settle (no flicker or row heights jumping back and forth as the vertical scrollbar appears and the width changes).
  - [ ] **Nothing is cut off.** In split mode, look at a long line of CJK text (or emoji) and a long line containing tabs, at a few window widths: every character must be visible (a row may end with a little blank space; that is expected).
  - [ ] **Split to unified keeps the pixel position, not the row** (known, left as is): switching modes mid-file can land a little away from the line you were reading. Note if it bothers you: ______
- [ ] **Uninstall GitKraken.** This is the success test for Phase 5. Do it only after the items above; record the date and anything that made you hesitate: ______.

## File views owner checklist

File history and blame (opened from the file menus) are new; the checks below need the real app and a real repository, so none was run by Claude. Do the read-only items on the big team repo (it is never written to) and the rest on a throwaway clone. Rough edges go on the lines at the end.

- [ ] **History of a renamed file.** Open the history of a file that was renamed at least once (`git log --follow -- <file>` shows the older names). The list must continue past the rename with the same commits `git log --follow` shows, the commit that renamed it carries the R badge and the old path, and a row opens that commit's diff of the file under its name at that time.
- [ ] **Blame of the working copy with a staged and an unstaged edit.** In a throwaway clone, change one line and stage it (`git add`), change another line without staging. Open Blame from the working copy: both edited lines read "Uncommitted" (no sha button, no click action), the other lines show their real author, date and sha, and the result matches `git blame <file>`.
- [ ] **Blame at a commit from the history list.** Open a file's History, right-click a row, "Blame at this commit": the header reads "at" and that commit's short sha, the lines match `git blame <sha> -- <file>`, and the History | Blame switch keeps the file and the commit. Click a sha in the gutter: the commit is selected in the graph and the file view closes. Hover the gutter: the tooltip shows the summary, author, full date and sha. Switch to History and back: the blame reloads for the same file and commit.
- [ ] **A file larger than the cap.** Open Blame of a file over 5 MiB or over 50,000 lines (or a binary file): the view shows its own message ("This file is larger than 5 MiB or 50,000 lines, so blame is not shown." or the binary one), nothing hangs, and History of the same file still works. An empty file says "This file is empty."
- [ ] **Keyboard use.** Tab reaches the History rows (Enter opens the diff) and, in Blame, the sha buttons of the visible chunks (Enter shows the commit in the graph); the focus ring is visible on both; Esc closes the file view and returns to the graph without losing the selected commit.
- [ ] **Long lines and sideways scrolling.** In Blame of a file with very long lines (a minified file or a lock file), the lines do not wrap and the whole table scrolls sideways while the gutter stays at the left edge; CRLF files show no stray glyph at the end of lines.
- [ ] **Scrolling a 10,000-line file on the big team repo (read-only).** Blame a file of about 10,000 lines or more and drag the scrollbar from top to bottom and back: scrolling stays smooth with no blank rows left behind, the first and last lines render, and Activity Monitor shows no memory climb while scrolling: ______. Note how long the first blame of that file took to appear: ______.
- [ ] **Rough edges in the file views** (what you did, what you expected, what happened):
  - ______

## Windows native owner checklist

Needs a Windows 10 (1809+) or Windows 11 x64 PC with Git for Windows. CI (the next section) ran the Rust tests, clippy, the frontend tests and build, and the NSIS installer build on Windows; the app itself has not been run on Windows, so everything below is for you to try. Use a **throwaway clone** with a local bare remote for anything that writes (never `~/code/team-repo`), a remote that needs your real credentials (Git Credential Manager or SSH) for the fetch/pull/push item, and a fresh `GITLANE_DATA_DIR`. Check each result against `git status` and `git log --graph` in a terminal.

### Windows CI

Workflow `.github/workflows/windows.yml` on `windows-latest`, run [46226859446](https://github.com/MinhDuc0400/gitlane/actions/runs/46226859446) (commit `e0323f2`), all green: requirements check (`install.ps1 -CheckOnly`), `pnpm install`, Rust tests (`cargo test --workspace --no-fail-fast`), clippy (`-D warnings`), frontend tests, frontend build, and the NSIS installer build with upload. Artifact: `gitlane-windows-installer` (3.7 MB).

Coverage gap: 38 tests are gated with `#[cfg(unix)]` and do not run on Windows (`crates/gitlane-core/src/`: runner.rs 15, wip.rs 6, external.rs 5, git_bin.rs 3, filehist.rs 3, diff.rs 2, editor.rs 1, sys.rs 1, testutil.rs 1; `crates/gitlane-core/tests/conflicts.rs` 1; none in `src-tauri/`). They fall into these classes:

- Fake-program and script tests: a shell script stands in for `git`, the editor, `open` or `code` (runner, git_bin, external, `add -p` comparisons in wip, the process-tree kill in sys, POSIX editor-command quoting in editor.rs).
- Symlink tests: the symlink conflict that must never be written through, and blame of a symlink (creating symlinks needs privileges on Windows).
- Tests that write Windows-invalid file names (tab, quote, newline, backslash) in diff.rs, wip.rs and filehist.rs (history and blame); Windows-valid variants of these run on Windows.
- Unix file-mode tests (exec bit) in wip.rs and testutil.rs, and the unix-only "git not found" message.

Still unverified, so they stay on the owner checklist below: running the installed app, Ctrl shortcuts and the blocked browser keys in the real window, SmartScreen, credentials and ssh, cancel of a push, Explorer selecting the file, and the `code`/Notepad editor fallbacks.

- [ ] **Installer run once.** From a clone, run `powershell -ExecutionPolicy Bypass -File scripts\install.ps1`. It checks the requirements, builds, and runs the NSIS installer; Gitlane is installed for the current user without an administrator prompt. `scripts\install.ps1 -CheckOnly` prints "All requirements are present." and exits 0. The first launch may show SmartScreen (the app is not signed; a locally built installer carries no Mark-of-the-Web, so it may not): note whether it did, and if it did, More info, Run anyway. Uninstall through Settings, Apps works. Your PATH and PowerShell profile are unchanged.
- [ ] **Window renders.** The window opens at the default size with the title "Gitlane", the graph, side panel and toolbar draw correctly (no blank webview), text is sharp at your display scaling (try 100% and 150%), and the window resizes, maximises and restores.
- [ ] **Ctrl shortcuts.** Open the help overlay with Ctrl+/; it lists Ctrl, not the Mac symbols. Try each:
  - [ ] Ctrl+F find commits
  - [ ] Ctrl+R reload the tab (the webview does not reload the whole page)
  - [ ] F5, Ctrl+R and Ctrl+P do not reload or print the page (the window keeps its state, no print dialog), also while the cursor is in a text field; F3, Ctrl+G and Ctrl+F open no browser find bar (Ctrl+F opens Gitlane's own find)
  - [ ] Ctrl+Shift+F fetch
  - [ ] Ctrl+Shift+L pull (repo default mode)
  - [ ] Ctrl+Shift+P push
  - [ ] Ctrl+B new branch
  - [ ] Ctrl+Shift+S stash changes
  - [ ] Ctrl+W closes the tab, not the window (check in the built app: preventDefault must stop the default close). With an op running in the tab it asks first. With one tab left, the window stays open.
  - [ ] Esc closes the open diff view and the conflict view
  - [ ] Ctrl+Enter commits from the commit box
  - [ ] Shortcuts are ignored while typing in a text field, except the Ctrl ones that are meant to work there
- [ ] **Fetch, pull and push with your credentials.** On a repository whose remote needs your real credentials (Git Credential Manager prompt, or an SSH key), fetch, pull and push from the toolbar. The prompt appears (or the stored credential is used), no console window flashes, and the toast reports success. Check with `git ls-remote`.
- [ ] **Cancel a push.** Start a push that takes a while (a large push, or a remote that waits at a credential prompt) and press Cancel. The op stops, no `git` or `ssh` process is left running (Task Manager, Details), and the repository is in a clean state. On Windows Cancel ends the whole process group at once (there is no graceful signal first); a cancel after a branch move must still offer Restore. Windows terminates git without letting it clean up, so after Cancel check that no `.git\*.lock` file remains (for example `.git\index.lock`); if one does, note which, and git commands in that repository fail until it is deleted.
- [ ] **Rebase editor with a username containing a space.** With a Windows user name that contains a space (so the profile path is `C:\Users\First Last`), start an interactive rebase from the Gitlane rebase editor with a Reword and a Squash. The rebase runs, the new messages match `git log`, and no error mentions the editor command or a path.
- [ ] **Open in editor.** The editor is chosen in this order: `GITLANE_EDITOR`, then `code`, then Notepad. Open a file from the diff or the file list: with `GITLANE_EDITOR` set it uses that; with it unset and VS Code installed it opens in VS Code; with neither it opens in Notepad (not in whatever app the file type is associated with).
- [ ] **Show in Explorer.** The file context menu item reads "Show in Explorer" (not "Reveal in Finder"). Use it on a file at the repository root, on a file in a subfolder, and on a file whose path has spaces and a comma (for example a folder `my dir, v2`): in each case an Explorer window opens with the file selected, not just the folder. Open in editor works for the same files.

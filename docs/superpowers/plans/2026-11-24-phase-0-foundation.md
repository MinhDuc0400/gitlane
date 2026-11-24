# Phase 0 — Foundation Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** An app shell that opens `~/code/team-repo` in a repo tab, restores tabs on
relaunch, runs `git` with the owner's real environment, plus the test harness,
the 100k-commit synthetic repo generator and the memory measurement script that
every later phase relies on.

**Architecture:** Cargo workspace with two crates: `gitlane-core` (all Git and
environment logic, no UI, unit-tested against throwaway repos) and the Tauri 2
app crate in `src-tauri` (thin command layer + state). A React/TypeScript UI
built with Vite runs in a single Tauri window / single web view. Phase 0 talks to
Git only through the system `git` CLI; `gix` arrives in Phase 1.

**Tech Stack:** Rust stable (via Homebrew `rustup`), Tauri 2, React 18 + TypeScript
+ Vite, pnpm 9, Node 22, Vitest + Testing Library, `tauri-plugin-dialog`.

**Spec:** `docs/superpowers/specs/2026-11-24-git-gui-design.md` (Phase 0 section
and "How it's built").

## Global Constraints

- Platform: macOS on Apple Silicon only (owner runs macOS 26.6, arm64).
- Working name **Gitlane**; Tauri `productName` `Gitlane`, identifier
  `dev.gitlane.app`, Rust app crate/binary `gitlane`, core crate `gitlane-core`.
- **One window, one web view** for the whole app. Repo tabs are UI tabs.
- Use the system `git` CLI; prefer `/opt/homebrew/bin/git` when it exists.
  Minimum supported git version: **2.38** (needed later for `rebase.updateRefs`).
- Every `git` invocation runs with `GIT_TERMINAL_PROMPT=0`,
  `SSH_ASKPASS_REQUIRE=never`, stdin closed unless input is supplied, and
  `-c color.ui=false -c core.quotepath=false`.
- Read-only invocations additionally run with `--no-optional-locks` and
  `GIT_OPTIONAL_LOCKS=0`.
- At launch the app captures the environment of the user's login shell
  (`$SHELL`, fallback `/bin/zsh`) and uses it for every `git` call.
- On `git` failure, surface `git`'s stderr verbatim to the UI.
- **Never write to `~/code/team-repo`.** Tests create throwaway repos in temp dirs.
  Opening team-repo in the app is allowed (Phase 0 only runs read-only commands).
- Memory is measured as the sum of the macOS physical footprint (`footprint`)
  of **all** the app's processes, including WebKit helper processes.

## Review Focus

1. **Noisy or slow login shell** (oh-my-zsh, nvm, prompts, a shell that hangs) —
   env capture must time out after 5 s, fall back, and the app must still start
   (Task 2 tests `capture_times_out_and_falls_back`, `capture_ignores_shell_noise`).
2. **Paths with spaces and non-ASCII** (the owner has `~/code/gitcracken-GitCracken-v8.4.0 2`)
   — opening and running git must work (Task 4 test `opens_repo_with_space_and_unicode_in_path`).
3. **Saved tab whose folder was moved or deleted** — app still launches; that tab
   shows an error with its path instead of vanishing (Task 5 test
   `missing_repo_tab_is_kept_with_error`).
4. **Non-UTF-8 bytes in git output** (file names, commit messages in other
   encodings) — runner keeps stdout as bytes and never panics on stderr
   (Task 3 test `non_utf8_output_does_not_panic`).
5. **Same repo opened twice, or via a subfolder** — one tab, which becomes active
   (Task 5 test `opening_subfolder_of_open_repo_activates_existing_tab`).

---

## File Structure

```
Cargo.toml                         workspace: members crates/gitlane-core, src-tauri
package.json, pnpm-lock.yaml       UI + @tauri-apps/cli scripts
vite.config.ts, tsconfig.json, index.html
src/main.tsx                       React entry
src/App.tsx                        layout: toolbar (tab strip) + body
src/api.ts                         typed wrappers around Tauri invoke()
src/types.ts                       TS mirrors of Rust DTOs
src/components/TabStrip.tsx        tab strip (+, close, active)
src/components/RepoPlaceholder.tsx body for a tab: name, path, HEAD or error
src/components/TabStrip.test.tsx
crates/gitlane-core/src/lib.rs
crates/gitlane-core/src/env.rs     login-shell env capture
crates/gitlane-core/src/git_bin.rs git discovery + version
crates/gitlane-core/src/runner.rs  git command runner
crates/gitlane-core/src/repo.rs    open/validate repo, HEAD state
crates/gitlane-core/src/tabs.rs    tab list model + JSON persistence
crates/gitlane-core/src/testutil.rs  throwaway repo builder (feature "testutil")
crates/gitlane-core/src/bin/gen-synthetic-repo.rs
src-tauri/                         Tauri app crate "gitlane"
src-tauri/src/main.rs, lib.rs
src-tauri/src/state.rs             AppState { runner, tabs, data_dir }
src-tauri/src/commands.rs          #[tauri::command]s
scripts/measure-memory.mjs         memory measurement
scripts/lib/footprint.mjs          footprint JSON parsing (unit-tested)
scripts/lib/footprint.test.mjs
docs/measurements.md               recorded measurements per phase
```

---

### Task 1: Toolchain and project scaffold

**Files:**
- Create: `Cargo.toml`, `crates/gitlane-core/Cargo.toml`, `crates/gitlane-core/src/lib.rs`,
  `src-tauri/**` (via `tauri init`), `package.json`, `vite.config.ts`, `tsconfig.json`,
  `index.html`, `src/main.tsx`, `src/App.tsx`, `README.md`
- Modify: `.gitignore` (add `src-tauri/target/`, `src-tauri/gen/`)

**Interfaces:**
- Produces: `pnpm tauri dev` launches a window titled `Gitlane`; `cargo test --workspace`
  and `pnpm test` (Vitest) both run; core crate importable as `gitlane_core`.

- [ ] **Step 1: Install Rust — needs the owner's OK (installs software).**
  Run: `brew install rustup && /opt/homebrew/opt/rustup/bin/rustup default stable`
  Then make `cargo` available: add `/opt/homebrew/opt/rustup/bin` to PATH for this
  shell (and tell the owner to add it to `~/.zshrc`).
  Expected: `cargo --version` prints a stable version.
- [ ] **Step 2: Scaffold UI.** `package.json` (name `gitlane`, `"type": "module"`), deps
  `react@18`, `react-dom@18`, `@tauri-apps/api@2`, `@tauri-apps/plugin-dialog@2`;
  devDeps `vite`, `@vitejs/plugin-react`, `typescript`, `@tauri-apps/cli@2`, `vitest`,
  `jsdom`, `@testing-library/react`, `@testing-library/jest-dom`. Scripts: `dev`,
  `build`, `tauri`, `test` (`vitest run`). `App.tsx` renders `<h1>Gitlane</h1>`.
- [ ] **Step 3: Scaffold Tauri** with `pnpm tauri init` (app name `Gitlane`, window
  title `Gitlane`, dev URL `http://localhost:5173`, frontend dist `../dist`), then set
  identifier `dev.gitlane.app`, a single window `main` 1400×900, and add
  `tauri-plugin-dialog`.
- [ ] **Step 4: Workspace.** Root `Cargo.toml` with `members = ["crates/gitlane-core",
  "src-tauri"]`, `resolver = "2"`. Core crate: `thiserror`, `serde` (derive),
  `serde_json`; dev-deps `tempfile`; feature `testutil` (enables `tempfile` as a
  normal dep). `src-tauri` depends on `gitlane-core`.
- [ ] **Step 5: Verify.**
  Run: `cargo test --workspace && pnpm test && pnpm build`
  Expected: all succeed (0 tests is fine). Run `pnpm tauri dev`: a window titled
  `Gitlane` shows the heading. Close it.
- [ ] **Step 6: README** — one paragraph: what Gitlane is, prerequisites (Rust via
  Homebrew rustup, Node 22, pnpm 9), `pnpm install`, `pnpm tauri dev`, `cargo test --workspace`.
- [ ] **Step 7: Commit** `chore: scaffold Tauri 2 + React workspace`.

---

### Task 2: Login-shell environment and git discovery

**Files:**
- Create: `crates/gitlane-core/src/env.rs`, `crates/gitlane-core/src/git_bin.rs`
- Modify: `crates/gitlane-core/src/lib.rs` (pub mod)

**Interfaces:**
- Produces:
  - `pub type Env = std::collections::BTreeMap<String, String>;`
  - `pub fn capture_login_shell_env(shell: &Path, timeout: Duration) -> Result<Env, EnvError>`
  - `pub fn launch_env() -> Env` — `$SHELL` (fallback `/bin/zsh`), 5 s timeout; on any
    error returns the current process env with `PATH` prefixed by
    `/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin` and logs the error to stderr.
  - `pub struct GitBinary { pub path: PathBuf, pub version: (u32, u32, u32) }`
  - `pub fn find_git(env: &Env) -> Result<GitBinary, GitBinError>` —
    `/opt/homebrew/bin/git` if executable, else first `git` on `env["PATH"]`; runs
    `git --version`; error `GitBinError::TooOld { found, min: (2,38,0) }` below 2.38,
    `GitBinError::NotFound` if none.
  - `pub fn parse_git_version(s: &str) -> Option<(u32, u32, u32)>`

- [ ] **Step 1: Write failing tests** in `env.rs` / `git_bin.rs` `#[cfg(test)]`:
  - `parse_git_version("git version 2.51.2\n") == Some((2,51,2))`;
    `parse_git_version("git version 2.39.5 (Apple Git-154)") == Some((2,39,5))`;
    `parse_git_version("nope") == None`.
  - `capture_reads_env_from_shell`: fake shell = temp script that ignores its args
    and prints the start marker, `FOO=bar\0PATH=/x\0` (NUL-separated), end marker →
    map has `FOO=bar`, `PATH=/x`.
  - `capture_ignores_shell_noise`: fake shell prints `Welcome!\n` before the start
    marker and `bye\n` after the end marker → same map.
  - `capture_times_out_and_falls_back`: fake shell `sleep 30`, timeout 200 ms →
    `Err(EnvError::Timeout)` returned in under 1 s, child killed.
  - `find_git_prefers_path_order_and_rejects_old`: temp dir with stub `git` script
    printing `git version 2.20.0` first on PATH → `TooOld`; stub printing
    `git version 2.45.1` → `Ok` with that path. (Test only exercises the PATH branch:
    make the Homebrew-path check injectable, e.g. `find_git_in(env, preferred: &[&Path])`.)
- [ ] **Step 2: Run** `cargo test -p gitlane-core` — expect FAIL (not defined).
- [ ] **Step 3: Implement.** Capture command:
  `<shell> -l -i -c 'printf "__GITLANE_ENV_START__"; /usr/bin/env -0; printf "__GITLANE_ENV_END__"'`
  with stdin null; parse only bytes between the markers; split on `\0`, then on the
  first `=`. Kill the child on timeout.
- [ ] **Step 4: Run** `cargo test -p gitlane-core` — expect PASS.
- [ ] **Step 5: Commit** `feat(core): login-shell env capture and git discovery`.

---

### Task 3: Git runner and throwaway-repo test harness

**Files:**
- Create: `crates/gitlane-core/src/runner.rs`, `crates/gitlane-core/src/testutil.rs`
- Modify: `crates/gitlane-core/src/lib.rs`

**Interfaces:**
- Consumes: `Env`, `GitBinary` (Task 2).
- Produces:
  - `pub struct GitRunner { git: GitBinary, env: Env }`, `GitRunner::new(git, env)`,
    `GitRunner::git(&self) -> &GitBinary`; `GitRunner` is `Clone + Send + Sync`.
  - `pub enum Access { Read, Write }`
  - `pub struct GitOutput { pub stdout: Vec<u8>, pub stderr: String }` (stderr lossy UTF-8)
  - `pub enum GitError { Spawn(String), Failed { code: Option<i32>, stderr: String, args: Vec<String> }, Timeout }`
    (implements `Display` showing stderr verbatim; `serde::Serialize` as
    `{ kind, message }` for the UI)
  - `pub fn run(&self, cwd: &Path, args: &[&str], access: Access) -> Result<GitOutput, GitError>`
  - `pub fn run_streaming(&self, cwd: &Path, args: &[&str], access: Access, on_line: &mut dyn FnMut(StreamLine)) -> Result<(), GitError>`
    with `pub enum StreamLine { Stdout(String), Stderr(String) }`, lines delivered as
    they arrive.
  - `testutil` (feature `testutil` or `cfg(test)`):
    `pub struct TestRepo { pub dir: TempDir }` with `TestRepo::new() -> TestRepo`
    (`git init -b main`, local `user.name`/`user.email`, `commit.gpgsign=false`),
    `TestRepo::new_in(path_name: &str)` (creates the repo in a subfolder with that
    exact name), `path() -> &Path`, `commit(msg, files: &[(&str, &str)]) -> String` (sha),
    `branch(name)`, `checkout(name)`, `merge(name, msg) -> String`,
    `git(args) -> String` (stdout, panics on failure). Uses `std::process::Command`
    directly (not `GitRunner`), so the harness doesn't depend on the code under test.

- [ ] **Step 1: Write failing tests** in `runner.rs`:
  - `run_returns_stdout`: `rev-parse --is-inside-work-tree` in a `TestRepo` → stdout `true\n`.
  - `failure_returns_stderr_verbatim`: `rev-parse does-not-exist` → `GitError::Failed`
    whose `stderr` contains `does-not-exist`.
  - `sets_safety_env`: runner built with a stub "git" script that prints its env and
    args → output contains `GIT_TERMINAL_PROMPT=0`, `SSH_ASKPASS_REQUIRE=never`,
    `color.ui=false`, `core.quotepath=false`; with `Access::Read` also
    `GIT_OPTIONAL_LOCKS=0` and `--no-optional-locks`; with `Access::Write` neither.
  - `uses_supplied_env_not_process_env`: env map with `GITLANE_PROBE=1` → stub sees it.
  - `streaming_delivers_lines_in_order`: stub prints `a`, `b` to stdout and `e` to
    stderr → callback receives `Stdout("a")`, `Stdout("b")`, `Stderr("e")` (stdout order preserved).
  - `non_utf8_output_does_not_panic`: stub "git" script printing byte `0xFF` to both
    stdout and stderr (macOS APFS rejects non-UTF-8 file names, so don't commit
    one) → `run` returns `Ok`, stdout contains `0xFF`, stderr contains `U+FFFD`;
    `run_streaming` also completes without panicking.
- [ ] **Step 2: Run** `cargo test -p gitlane-core runner` — expect FAIL.
- [ ] **Step 3: Implement** `runner.rs` and `testutil.rs`. Argument order:
  `git [--no-optional-locks] -c color.ui=false -c core.quotepath=false <args...>`;
  `env_clear()` then apply the captured `Env`, then the safety vars.
- [ ] **Step 4: Run** `cargo test -p gitlane-core` — expect PASS.
- [ ] **Step 5: Commit** `feat(core): git command runner and test repo harness`.

---

### Task 4: Open a repo

**Files:**
- Create: `crates/gitlane-core/src/repo.rs`
- Modify: `crates/gitlane-core/src/lib.rs`

**Interfaces:**
- Consumes: `GitRunner`, `Access::Read`, `TestRepo` (Task 3).
- Produces:
  - `#[derive(Serialize, Clone, Debug, PartialEq)] #[serde(tag = "kind")] pub enum HeadState { Branch { name: String }, Detached { sha: String }, Unborn { name: String } }`
  - `#[derive(Serialize, Clone, Debug)] pub struct RepoInfo { pub root: PathBuf, pub git_dir: PathBuf, pub name: String, pub head: HeadState }`
    (`name` = last component of `root`)
  - `pub enum RepoError { NotARepo(PathBuf), Bare(PathBuf), Git(GitError) }` — Serialize
    like `GitError`; messages: `"Not a Git repository: <path>"`,
    `"Bare repositories aren't supported: <path>"`.
  - `pub fn open_repo(runner: &GitRunner, path: &Path) -> Result<RepoInfo, RepoError>`
    using only read-only commands: `rev-parse --is-bare-repository --show-toplevel --absolute-git-dir`,
    then `symbolic-ref -q --short HEAD` and `rev-parse -q --verify HEAD`.

- [ ] **Step 1: Write failing tests:**
  - `opens_repo_root`: `TestRepo` with one commit → `root` == canonicalized dir,
    `head == Branch { name: "main" }`.
  - `opens_from_subfolder`: path `<repo>/a/b` (created) → same `root`.
  - `unborn_head`: fresh repo, no commits → `Unborn { name: "main" }`.
  - `detached_head`: checkout `HEAD~0` detached → `Detached { sha }` with 40-hex sha.
  - `not_a_repo`: plain temp dir → `RepoError::NotARepo`.
  - `bare_repo_rejected`: `git init --bare` → `RepoError::Bare`.
  - `opens_repo_with_space_and_unicode_in_path`: `TestRepo::new_in("repo 2 Ức")`
    → opens, `name == "repo 2 Ức"`.
- [ ] **Step 2: Run** `cargo test -p gitlane-core repo` — expect FAIL.
- [ ] **Step 3: Implement** `open_repo`.
- [ ] **Step 4: Run** `cargo test -p gitlane-core` — expect PASS.
- [ ] **Step 5: Commit** `feat(core): open repository and read HEAD state`.

---

### Task 5: Repo tabs — model, persistence, Tauri commands, UI

**Files:**
- Create: `crates/gitlane-core/src/tabs.rs`, `src-tauri/src/state.rs`,
  `src-tauri/src/commands.rs`, `src/api.ts`, `src/types.ts`,
  `src/components/TabStrip.tsx`, `src/components/RepoPlaceholder.tsx`,
  `src/components/TabStrip.test.tsx`
- Modify: `src-tauri/src/lib.rs`, `src/App.tsx`

**Interfaces:**
- Consumes: `launch_env`, `find_git` (Task 2), `GitRunner` (Task 3), `open_repo`, `RepoInfo`, `RepoError` (Task 4).
- Produces:
  - core `tabs.rs`: `#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)] pub struct SavedTabs { pub paths: Vec<PathBuf>, pub active: Option<usize> }`;
    `pub fn load_tabs(file: &Path) -> SavedTabs` (missing or invalid JSON → default);
    `pub fn save_tabs(file: &Path, tabs: &SavedTabs) -> std::io::Result<()>` (write to
    temp file then rename); `impl SavedTabs { pub fn add_or_activate(&mut self, root: PathBuf) -> usize; pub fn close(&mut self, index: usize); pub fn set_active(&mut self, index: usize) }`.
  - Tab file: `<data_dir>/tabs.json`, where `data_dir` = env `GITLANE_DATA_DIR` if
    set, else Tauri `app_data_dir()`.
  - DTO `#[derive(Serialize)] pub struct TabView { pub path: PathBuf, pub repo: Option<RepoInfo>, pub error: Option<String> }`,
    `pub struct TabsView { pub tabs: Vec<TabView>, pub active: Option<usize> }`.
  - Tauri commands (all return `Result<TabsView, String>`, error = message text):
    `get_tabs()`, `open_repo_tab(path: String)`, `close_tab(index: usize)`,
    `set_active_tab(index: usize)`.
  - Launch: build `GitRunner` from `launch_env()` + `find_git`; if `find_git` fails,
    every tab shows that error. Load `tabs.json`, re-open each path. If the process
    has a positional CLI argument (a path), call `add_or_activate` for it after loading.
  - UI: `src/types.ts` mirrors `TabsView`/`TabView`/`RepoInfo`/`HeadState`;
    `src/api.ts` exports `getTabs()`, `openRepoTab(path)`, `closeTab(i)`, `setActiveTab(i)`
    returning `Promise<TabsView>`.
  - `<TabStrip tabs active onSelect onClose onAdd />`: one button per tab showing
    the repo name (or the folder name in error state, with a warning mark), active tab
    has `aria-selected="true"`, `×` close button per tab, `+` button calls `onAdd`.
  - `+` opens the dialog plugin folder picker, then `openRepoTab`. Errors from
    `openRepoTab` show in a dismissible banner with the message verbatim.
  - `<RepoPlaceholder tab />`: repo name, root path, HEAD text
    (`main`, `detached at 1a2b3c4`, `main (no commits yet)`), or the error text and path.

- [ ] **Step 1: Write failing Rust tests** in `tabs.rs`:
  - `add_or_activate_dedupes`: add A, add B, add A again → 2 paths, active = 0.
  - `close_adjusts_active`: [A,B,C] active 2, close 2 → active 1; close all → active `None`.
  - `load_missing_or_corrupt_file_gives_default`: nonexistent file and a file with
    `{not json` both → `SavedTabs::default()`.
  - `save_then_load_roundtrip`.
- [ ] **Step 2: Write failing Rust tests** for the launch/restore/open logic — put it
  in plain functions in `state.rs` so it's testable without Tauri:
  `pub fn restore(runner: &GitRunner, saved: &SavedTabs) -> TabsView` and
  `pub fn open_tab(runner: &GitRunner, saved: &mut SavedTabs, path: &Path) -> Result<TabsView, String>`
  (opens the repo, then `add_or_activate(info.root)`; the Tauri commands call these):
  - `missing_repo_tab_is_kept_with_error`: saved [existing repo, deleted path] →
    2 tabs, second has `repo: None`, `error` contains the path.
  - `opening_subfolder_of_open_repo_activates_existing_tab`: open root, then open
    `<root>/sub` → still 1 tab, active 0 (dedupe uses `RepoInfo.root`, not the input path).
- [ ] **Step 3: Write failing UI test** `TabStrip.test.tsx`: renders two tabs (one
  error) → both names visible, active has `aria-selected="true"`, clicking `×` on
  tab 2 calls `onClose(1)`, clicking `+` calls `onAdd`.
- [ ] **Step 4: Run** `cargo test --workspace && pnpm test` — expect FAIL.
- [ ] **Step 5: Implement** core, state, commands, UI. Save `tabs.json` after every
  change.
- [ ] **Step 6: Run** `cargo test --workspace && pnpm test` — expect PASS.
- [ ] **Step 7: Manual check.** `pnpm tauri dev`; `+` → choose `~/code/team-repo` → tab
  `team-repo` shows its branch. Open `~/code/team-repo/src` → same tab activates. Quit and
  relaunch → tab restored.
- [ ] **Step 8: Commit** `feat: repo tabs with persistence`.

---

### Task 6: Synthetic 100k-commit repo generator

**Files:**
- Create: `crates/gitlane-core/src/bin/gen-synthetic-repo.rs`
- Modify: `crates/gitlane-core/Cargo.toml` (bin target; no extra deps — use an
  in-file xorshift64* PRNG seeded from `--seed`)

**Interfaces:**
- Produces: CLI
  `cargo run -p gitlane-core --release --bin gen-synthetic-repo -- --out <dir> [--commits 100000] [--branches 600] [--merge-ratio 0.35] [--seed 42]`
  creating a non-bare repo at `<dir>` (error if it exists and isn't empty) with:
  `main` plus feature branches that fork from `main`, get 1–20 commits and are merged
  back with `--no-ff`-style merge commits; branches still open at the end are kept as
  `refs/remotes/origin/<name>`, ~10% of them also as local branches; total commits
  == `--commits` exactly; merge commits ≈ `--merge-ratio` of total; author dates
  increasing; then `git commit-graph write --reachable`. Prints a one-line summary.
  Also exposes `pub fn generate(opts: &GenOpts, git: &Path) -> io::Result<GenSummary>`
  in the binary module for testing (`GenSummary { commits, merges, remote_branches, local_branches }`).

- [ ] **Step 1: Write failing test** (in the bin file, `#[cfg(test)]`):
  `small_repo_matches_shape`: `--commits 500 --branches 20 --seed 7` →
  `git rev-list --all --count` == 500; merges (`rev-list --all --merges --count`)
  between 0.25×500 and 0.45×500; `git for-each-ref refs/remotes/origin` count ≥ 1;
  `git fsck --no-progress` exits 0; same seed twice → identical `rev-parse main`.
- [ ] **Step 2: Run** `cargo test -p gitlane-core --bin gen-synthetic-repo` — expect FAIL.
- [ ] **Step 3: Implement** by writing one `git fast-import` stream (blobs inline,
  `commit`/`merge` commands, `reset` for remote refs) piped to
  `git fast-import --quiet`, then `git checkout main`.
- [ ] **Step 4: Run** the test — expect PASS.
- [ ] **Step 5: Verify scale.** Run with defaults into
  `~/code/.gitlane-fixtures/synthetic-100k` (outside the repo).
  Expected: finishes in under 2 minutes; summary shows 100000 commits.
- [ ] **Step 6: Commit** `feat(tools): synthetic large-repo generator`.

---

### Task 7: Memory measurement script and Phase 0 baseline

**Files:**
- Create: `scripts/measure-memory.mjs`, `scripts/lib/footprint.mjs`,
  `scripts/lib/footprint.test.mjs`, `scripts/lib/fixtures/footprint-sample.json`,
  `docs/measurements.md`
- Modify: `package.json` (script `measure`)

**Interfaces:**
- Consumes: app binary accepts a positional repo path and `GITLANE_DATA_DIR` (Task 5).
- Produces:
  - `node scripts/measure-memory.mjs gitlane --binary <path> --repo <path> [--settle 60]`:
    snapshot pids of running `com.apple.WebKit.*` processes; launch `<binary> <repo>`
    with `GITLANE_DATA_DIR` set to a fresh temp dir; wait `--settle` seconds; target
    = the app pid + its descendants + `com.apple.WebKit.*` pids that appeared after
    launch; run `footprint -j <tmp.json> -p <pid>...`; print one row per process
    (pid, name, MB) and `TOTAL <n> MB`; quit the app.
  - `node scripts/measure-memory.mjs gitkraken`: targets every running process whose
    executable path contains `/GitKraken.app/`; prints a reminder that only
    `~/code/team-repo` should be open in GitKraken; same output format.
  - `scripts/lib/footprint.mjs`: `export function totalsFromFootprintJson(json): { pid: number, name: string, bytes: number }[]`
    and `export function sumMB(rows): number` (MiB, one decimal).
  - Exit code 1 with a clear message if a target process list is empty.

- [ ] **Step 1: Capture a real fixture:** `footprint -j scripts/lib/fixtures/footprint-sample.json -p $$`
  (and a second pid if available) to learn the actual JSON shape.
- [ ] **Step 2: Write failing test** `footprint.test.mjs` (Vitest): parsing the fixture
  returns ≥1 row with numeric `pid`, non-empty `name`, `bytes > 0`;
  `sumMB([{bytes: 1048576}, {bytes: 524288}]) === 1.5`.
- [ ] **Step 3: Run** `pnpm vitest run scripts` — expect FAIL.
- [ ] **Step 4: Implement** both files.
- [ ] **Step 5: Run** `pnpm vitest run scripts` — expect PASS.
- [ ] **Step 6: Baseline.** `pnpm tauri build --debug`, then
  `node scripts/measure-memory.mjs gitlane --binary <built binary> --repo ~/code/team-repo`.
  Record date, git sha, per-process rows and TOTAL in `docs/measurements.md` under
  "Phase 0 baseline". If the owner has GitKraken open with only team-repo, also record
  `node scripts/measure-memory.mjs gitkraken`; otherwise note it as pending.
  (Phase 0 has no target to meet; the idle ≤ 300 MB target starts in Phase 1.)
- [ ] **Step 7: Commit** `feat(tools): memory measurement script and Phase 0 baseline`.

---

## Phase 0 done when

- `cargo test --workspace` and `pnpm test` pass.
- The app opens `~/code/team-repo` in a tab, dedupes subfolder opens, restores tabs after
  relaunch, and shows an error tab for a moved repo.
- The synthetic 100k repo exists and the measurement script prints a TOTAL for
  Gitlane on team-repo, recorded in `docs/measurements.md`.

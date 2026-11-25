# Phase 2 — Everyday Changes Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Gitlane replaces GitKraken for *daily commit/push work*: a WIP row and panel,
working-copy and staged diffs with file / hunk / line staging, discard, commit and amend
with live hook output, fetch / pull / push / force-push, branch, stash and tag actions,
the simple commit-menu items, an operation-in-progress banner and "Restore previous HEAD".

**Architecture:** Every write is one variant of a tagged `Op` enum in the core crate,
run through one Tauri command (`run_op`). The app wraps each op in `Sessions::write_op`,
which serialises ops per repo, suppresses the file watcher while git runs, then does one
refresh (skipping the graph rebuild when a cheap refs fingerprint is unchanged) before
the command returns. Working-copy state comes from `git status --porcelain=v2`; diffs
for display and for staging come from the same `git diff` call with fixed flags, and
hunk/line patches are cut from its **raw bytes** and applied with `git apply --cached
--recount`. Long-running ops stream lines to the UI as `op-output` events and can be
cancelled (process-group kill). The UI queues ops per repo (`useOps`) and shows a
streamed-output panel for commit / fetch / pull / push / continue.

**Tech Stack:** Rust (Homebrew rustup), `gix`, `notify`, `libc`; Tauri 2 +
`@tauri-apps/plugin-dialog` (native `ask` / `save`); React 18 + TypeScript + Vite;
Vitest + Testing Library. No new dependencies are needed.

**Spec:** `docs/superpowers/specs/2026-11-24-git-gui-design.md` (Goals 2–5, 8–9, 14;
"How it's built"; "Calls made after builder review"; Anti-goals; Performance target;
Phase 2). Carry-forward: `.superpowers/sdd/phase-2-carry-forward.md`. Format model:
`docs/superpowers/plans/2026-11-25-phase-1-read-only-viewer.md`.

## Builder calls (owner may override)

1. **One write command.** Every write is an `Op` variant sent to `run_op(root, opId, op)`; ops
   per repo run one at a time (UI queue; the backend refuses a concurrent second local op).
2. **Watcher suppression.** Watcher callbacks during an app op are dropped; one forced refresh
   runs right after the op, before `run_op` returns. A refs rebuild is skipped whenever the
   refs fingerprint (`for-each-ref` + HEAD) is unchanged — this also absorbs late FSEvents.
3. **No terminal, no editor.** Every git child runs in its own session (`setsid`), so ssh and
   credential helpers cannot prompt; write calls set `GIT_EDITOR=true`, `GIT_MERGE_AUTOEDIT=no`.
   Banner *Continue* therefore keeps the message git prepared (editing it is Phase 3).
4. **Hunk/line staging limits.** Not offered with *Ignore whitespace* on, for untracked,
   renamed/copied, binary or too-large entries; line selection is refused in a hunk that changes
   the end-of-file newline (stage that hunk whole). Line selection only in unified mode.
5. **Apply flags.** `git apply --recount --whitespace=nowarn` (+ `--cached`, `-R` as needed):
   staging never rejects or rewrites content because of whitespace rules.
6. **Discard.** Untracked files are deleted (`git clean`) after confirmation; *Discard all*
   resets unstaged tracked changes and deletes untracked files, keeping staged changes.
7. **WIP row** is a fixed row above the scrolling graph (not a graph row), always shown.
8. **Fetch** = `git fetch --all --prune`; auto-fetch only the active tab, default every 1 min,
   choices Off / 1 / 5 / 15 min; failures mark the Fetch button (no toast). Fetch interval and
   pull mode live in `localStorage`.
9. **Push** without upstream: remote = `remote.pushDefault` → `origin` → the only remote
   (`git push -u <remote> <branch>`). Force-push (`--force-with-lease`) is offered from the Push
   menu and after a *non-fast-forward* rejection; a *fetch first* rejection suggests Pull.
10. **Remote branch double-click:** local branch tracking it → switch; same-name local → switch;
    else `git switch -c <name> --track <remote>/<name>`.
11. **Stash** save includes untracked (`-u`); stashes are addressed by commit sha, index resolved
    at run time. Cherry-pick / revert of a merge commit use `-m 1` (first-parent rule).
12. **Restore previous HEAD:** last restore point per repo kept in UI memory, valid while HEAD
    equals the point's `after`; modes: soft reset → `--soft`, mixed → `--mixed`, hard reset /
    cherry-pick / revert → `--keep`, amend → `--soft`.
13. **Confirmations** use native `ask` dialogs; name/message prompts use an in-app modal.
    Beyond the spec's list, stash drop, tag delete and operation Abort also confirm.
14. **Peak-memory hook:** env `GITLANE_PERF_DIFF=<sha>:<path>` makes the app open that diff
    (forced) after first paint and close it 30 s later, so the peak target can be measured
    without clicking.

## Global Constraints

- macOS on Apple Silicon only. Names: product `Gitlane`, identifier `dev.gitlane.app`, app
  crate `gitlane` (lib `gitlane_lib`), core crate `gitlane-core` (lib `gitlane_core`).
  **One window, one web view**; repo tabs are UI tabs.
- `cargo` needs `export PATH="/opt/homebrew/opt/rustup/bin:$PATH"` in every shell.
- Every `git` call goes through `GitRunner` (prompts off: `GIT_TERMINAL_PROMPT=0`,
  `SSH_ASKPASS_REQUIRE=never`; `LC_ALL=en_US.UTF-8`; `-c color.ui=false -c core.quotepath=false`;
  from Task 2: own session via `setsid`, and `Access::Write` adds `GIT_EDITOR=true`,
  `GIT_MERGE_AUTOEDIT=no`). Reads (`status`, `diff`, `for-each-ref`, `rev-parse`, `ls-files`,
  `format-patch`, `stash list`) use `Access::Read`; everything that changes a repo uses
  `Access::Write`. Any call that takes paths uses the global `--literal-pathspecs` flag and puts
  paths after `--`.
- **Spec rule:** working-copy and staged diffs come from `git diff`; hunk/line staging builds the
  patch **from that output's raw bytes** and applies it with `git apply --cached --recount`.
  Never from `gix`, never from the lossy parsed `DiffLine.text`. Staging diffs always use
  `STAGING_DIFF_ARGS` (Task 3) so user diff config cannot change the patch format.
- **Every write runs inside `Sessions::write_op`** (Task 5) — that is how the watcher is
  suppressed and the UI refreshed. No Tauri command writes to a repo any other way, except
  `create_patch`, which writes only the chosen file.
- Credentials: system `git` only; if git needs a passphrase or password it fails (prompts off)
  and the app shows git's error plus the terminal hint (Task 8). Long-running commands
  (fetch, pull, push, commit hooks, continue/skip) stream output and can be cancelled; **no
  blind timeouts**.
- Destructive actions confirm first: hard reset, discard (file, hunk, lines, all), delete
  branch (and again for force-delete), delete remote branch, force-push, stash drop, tag
  delete, Abort. Failures show git's error **verbatim** (`GitError` Display = stderr).
- Spec values: background fetch **every minute, configurable, off-able**; push with no upstream
  sets it (**`-u origin`**); force-push uses **`--force-with-lease`**; huge-diff caps from Phase 1
  (`HUGE_DIFF_LINES = 5000`, `HUGE_DIFF_BYTES = 1 MiB`) apply to working diffs too.
- Memory (spec "Performance target"): idle, only `~/code/team-repo` open, settled 60 s: **≤ 300 MB**
  and ≤ one third of GitKraken; peak with the `package-lock.json` diff open: **≤ 450 MB**, back
  under the idle target within a minute of closing it.
- Never freeze the UI: all git work in `spawn_blocking` / background threads.
- **Never write to `~/code/team-repo`.** Write operations are tested only on throwaway `TestRepo`s,
  with a bare `TestRepo` as the remote (path remotes; never the network). Manual checks use a
  throwaway clone of team-repo.
- UI: dark theme, GitKraken layout; no new UI libraries (menus native via `src/menu.ts`,
  confirmations via `@tauri-apps/plugin-dialog`'s `ask`, prompts via our own modal; no
  CodeMirror in Phase 2). UI tests that need a DOM start with `// @vitest-environment jsdom`
  and mock `./api`, `@tauri-apps/api/event` and `./menu` as `src/App.test.tsx` does.
- `localStorage` access is wrapped in try/catch (as in `DiffView.tsx`).

## Review Focus

1. **Content and config that change patches** — CRLF lines, a missing newline at end of file,
   invalid UTF-8, and user config `diff.noprefix`, `diff.mnemonicPrefix`, `color.diff=always`,
   `diff.external`, `apply.whitespace=error` — hunk and line staging produce exactly the index a
   careful `git add -p` would, never a corrupted one (Task 4 `stage_lines_with_hostile_config`,
   `stage_hunk_crlf_and_invalid_utf8`, `no_eol_hunk_lines_rejected_hunk_ok`).
2. **The file changes between showing the diff and clicking Stage** (editor autosave, a coding
   agent) — nothing is applied, the user sees why, the diff reloads (Task 4
   `stale_hash_is_rejected`, Task 7 `failed_action_reloads_diff`).
3. **Credential and network trouble** — passphrase-protected key without an agent, missing
   remote, a server that hangs — git's error plus the terminal hint, never a hang, Cancel works
   (Task 2 `cancel_kills_process_group`, `child_has_no_controlling_terminal`; Task 8
   `cancel_stops_hung_fetch`, `auth_hint_patterns`).
4. **Unusual repo states** — unborn branch (first commit), detached HEAD, linked worktree, an
   operation started in the terminal (Task 3 `status_on_unborn_branch`,
   `operation_in_linked_worktree`; Task 4 `first_commit_on_unborn_branch`,
   `unstage_on_unborn_branch`; Task 8 `push_detached_head_fails_clearly`; Task 11
   `terminal_rebase_conflict_detected_and_aborted`).
5. **Bursts of our own writes** — a checkout touching thousands of files, a fetch updating
   hundreds of refs — no rebuild mid-op, exactly one refresh after, and an outside change right
   after is still seen (Task 5 `write_op_suppresses_watcher_and_refreshes_once`,
   `external_change_after_op_is_seen`).

---

## File Structure

```
crates/gitlane-core/src/diff_parse.rs  + unquote_c; C-quoted paths in headers (Task 1)
crates/gitlane-core/src/runner.rs      + RunOptions (stdin, env, ok codes), CancelToken, setsid (Task 2)
crates/gitlane-core/src/testutil.rs    + bare, clone_of, write, try_git, head (Task 2)
crates/gitlane-core/src/status.rs      working status (porcelain v2) + operation in progress (Task 3)
crates/gitlane-core/src/wip.rs         working diffs, patch hash, staging, discard, commit (Tasks 3–4)
crates/gitlane-core/src/patch.rs       raw-byte patch split + hunk/line patch building (Task 4)
crates/gitlane-core/src/ops.rs         Op enum, OpResult, RestorePoint, dispatch (Task 4; grows in 8, 9, 11)
crates/gitlane-core/src/remote.rs      fetch / pull / push, push remote choice, auth hint (Task 8)
crates/gitlane-core/src/branch.rs      branch, stash, tag operations (Task 9)
crates/gitlane-core/src/history.rs     commit-menu ops, sequencer continue/skip/abort, restore (Task 11)
crates/gitlane-core/src/refs.rs        + refs_fingerprint, pub stash_list (Tasks 5, 9)
crates/gitlane-core/src/watch.rs       + operation files classified as worktree (Task 3)
crates/gitlane-core/src/tabs.rs        + SavedTabs::replace_path (Task 1)
src-tauri/src/state.rs                 + rekey (Task 1)
src-tauri/src/session.rs               + write_op, suppression, fingerprint-checked refresh (Task 5)
src-tauri/src/commands.rs              + run_op, op_cancel, working_status, working_diff, create_patch, perf_diff_target
src/ops/{useOps.ts,OpPanel.tsx}        op queue, streamed output panel (Task 5)
src/dialogs/{confirm.ts,InputDialog.tsx}  native confirm wrapper, prompt modal (Tasks 5, 10)
src/wip/{useWorkingStatus.ts,WipPanel.tsx,WipFileList.tsx,CommitBox.tsx}  (Task 6)
src/diff/{DiffView.tsx,selection.ts}   WIP source, hunk/line actions (Task 7)
src/toolbar/{Toolbar.tsx,useAutoFetch.ts}  fetch/pull/push/branch/stash (Tasks 8, 10)
src/sidebar/refMenus.ts                branch/remote/tag/stash menus (Task 10)
src/graph/commitMenu.ts                commit context menu (Task 12)
src/banner/OperationBanner.tsx         operation in progress (Task 12)
scripts/measure-memory.mjs             + --peak-diff (Task 13)
docs/measurements.md                   + Phase 2 results (Task 13)
```

---

### Task 1: Carry-forward fixes

Items the carry-forward marks "must be fixed early": C-quoted paths (before hunk staging),
canonical-root keying, a separate sequence for watcher refreshes, and re-running find after
a refresh.

**Files:**
- Modify: `crates/gitlane-core/src/diff_parse.rs`, `crates/gitlane-core/src/diff.rs` (tests),
  `crates/gitlane-core/src/tabs.rs`, `src-tauri/src/state.rs`, `src-tauri/src/commands.rs`,
  `src/App.tsx`, `src/App.test.tsx`, `src/graph/GraphPane.tsx`, `src/graph/GraphPane.test.tsx`

**Interfaces:**
- Consumes: `parse_patch`, `clean_path`, `git_header_paths` (diff_parse.rs); `SavedTabs`,
  `TabCache::view`, `AppState::{view, mutate, is_open}`; `App.run`, `refreshTab`;
  `GraphPane.apply`, `graphFind`.
- Produces:
  - `pub fn unquote_c(raw: &[u8]) -> Option<Vec<u8>>` in `diff_parse.rs`: `None` unless `raw`
    starts with `"`; decodes `\a \b \t \n \v \f \r \" \\` and 3-digit octal `\ooo` up to the
    closing quote. `clean_path`, `diff --git` header splitting (either side may be quoted),
    `rename from` / `rename to` and `Binary files … and … differ` all unquote before stripping
    `a/` / `b/`.
  - `SavedTabs::replace_path(&mut self, old: &Path, new: PathBuf)` — replaces in place; if
    `new` is already present, removes `old` instead; `active` keeps pointing at the same tab.
  - `state.rs`: `pub fn rekey(saved: &mut SavedTabs, view: &TabsView) -> bool` — every tab whose
    `repo.root` differs from its `path` is re-keyed to the root; true if anything changed.
    `AppState::view` applies it (through `mutate`, so it persists) and rebuilds the view, so
    saved paths equal canonical roots and `is_open` / `close_tab` compare like with like.
  - `App.tsx`: watcher refreshes (`repo-changed` → `refreshTab`) use their own `refreshSeq`
    counter, apply their result only if no user `run()` started since they were issued and they
    are the newest refresh, and never set or clear the error banner.
  - `GraphPane`: on a generation change with the find bar open and a non-empty query, re-run
    `graphFind` with the last query (match index clamped) instead of dropping the matches.

- [ ] **Step 1: Write failing Rust tests.**
  - `diff_parse.rs` `unquote_c_cases`: `"\"a\\tb\""` → `a\tb`; `"\"q\\\"d\""` → `q"d`;
    `"\"\\303\\244.txt\""` → bytes of `ä.txt`; `b"plain"` → `None`.
  - `diff_parse.rs` `quoted_header_paths`: `diff --git "a/t\tab.txt" "b/t\tab.txt"` with
    `--- "a/t\tab.txt"` / `+++ "b/t\tab.txt"` → both paths `t<TAB>ab.txt`; a quoted rename
    (`rename from "x\ny"`, `rename to plain`) → `old_path` `x<LF>y`.
  - `diff.rs` `file_diff_of_paths_needing_quotes`: commit adding `tab\there.txt`,
    `new\nline.txt`, `back\\slash.txt`, `quo"te.txt` → `commit_files` lists the exact names and
    `file_diff` for each returns one hunk (no fallback).
  - `tabs.rs` `replace_path_in_place_and_dedupe`; `state.rs`
    `rekey_replaces_subfolder_path_with_root` (saved `<repo>/sub` → `[<root>]`, returns true),
    `rekey_dedupes_when_root_already_open` (saved `[root, root/sub]`, active 1 → `[root]`,
    active 0), `rekey_leaves_error_tabs_alone`.
- [ ] **Step 2: Write failing UI tests.**
  - `App.test.tsx` `watcher_refresh_does_not_override_tab_click`: `setActiveTab` pending; a
    `repo-changed` (refs) fires and `refreshTab` resolves first; then `setActiveTab` resolves →
    the view is `setActiveTab`'s. `watcher_refresh_keeps_error_banner`: banner shown, watcher
    refresh succeeds → banner still shown; a failing watcher refresh shows no banner.
  - `GraphPane.test.tsx` `find_reruns_after_refresh`: find `fix` → `1 of 3`; a refresh with a
    new generation → `graphFind(root, "fix")` called again and the status shows its new result.
- [ ] **Step 3: Run** `cargo test --workspace && pnpm test` — expect FAIL.
- [ ] **Step 4: Implement.**
- [ ] **Step 5: Run** `cargo test --workspace && pnpm test && pnpm build` — expect PASS.
- [ ] **Step 6: Commit** `fix: C-quoted diff paths, canonical tab roots, watcher refresh sequence, find after refresh`.

---

### Task 2: Runner for writes — stdin, extra env, cancel, no terminal

**Files:**
- Modify: `crates/gitlane-core/src/runner.rs`, `crates/gitlane-core/src/testutil.rs`

**Interfaces:**
- Consumes: `GitRunner::{run, run_streaming}`, `StreamLine`, `GitError` (Phase 0); `libc`.
- Produces:
  ```rust
  /// Shared handle; `cancel()` marks it and kills the running child's process group.
  #[derive(Clone, Default)] pub struct CancelToken { /* Arc<Mutex<{ cancelled: bool, pgid: Option<i32> }>> */ }
  impl CancelToken { pub fn new() -> Self; pub fn cancel(&self); pub fn is_cancelled(&self) -> bool }
  #[derive(Default)]
  pub struct RunOptions<'a> {
      pub stdin: Option<&'a [u8]>,
      pub env: &'a [(&'a str, &'a str)],   // applied after the defaults (may override them)
      pub ok_codes: &'a [i32],             // exit codes besides 0 that count as success
      pub cancel: Option<&'a CancelToken>,
  }
  GitError::Cancelled   // Display "Cancelled", serialized kind "cancelled"
  impl GitRunner {
      pub fn run_with(&self, cwd: &Path, args: &[&str], access: Access, opts: &RunOptions,
                      on_line: Option<&mut dyn FnMut(StreamLine)>) -> Result<GitOutput, GitError>;
  }
  ```
  - `run` and `run_streaming` become thin wrappers over `run_with` (behaviour unchanged).
    `run_with` always captures stdout (returned in `GitOutput`) and, when `on_line` is given, also
    delivers each stdout/stderr line; lines split on `\n` **and** `\r`, empty pieces skipped.
  - Every child: `pre_exec` → `libc::setsid()` (new session and process group: no controlling
    terminal, and `killpg` reaches hooks / ssh). stdin is written from its own thread (no
    deadlock on large input), else null.
  - `Access::Write` adds `GIT_EDITOR=true` and `GIT_MERGE_AUTOEDIT=no` (before `opts.env`).
  - Cancel: already cancelled → `Err(Cancelled)` without spawning; after spawn the token holds
    the pgid; `cancel()` sends `SIGTERM` to the group. Result is `Err(Cancelled)` only when the
    token was cancelled **and** the exit code is not a success code.
  - testutil: `TestRepo::bare() -> TestRepo` (`git init --bare -b main`),
    `TestRepo::clone_of(origin: &TestRepo) -> TestRepo` (clone by path, same user config),
    `write(&self, files: &[(&str, &str)])` (write, no staging), `write_bytes(&self, path: &str, bytes: &[u8])`,
    `try_git(&self, args: &[&str]) -> Result<String, String>` (stdout or stderr),
    `head(&self) -> String` (`rev-parse HEAD`).

- [ ] **Step 1: Write failing tests** in `runner.rs` (stub-script style of the existing tests):
  - `stdin_is_delivered`: stub `cat` with a 2 MiB input → stdout equals the input.
  - `write_access_sets_editor_env`: Write shows `GIT_EDITOR=true`, `GIT_MERGE_AUTOEDIT=no`;
    Read shows neither; `opts.env = [("GIT_EDITOR","vi")]` → `GIT_EDITOR=vi`.
  - `ok_codes_accept_exit_1`: stub prints `x` and exits 1 → with `ok_codes: &[1]` `Ok`, stdout `x\n`.
  - `cancel_kills_process_group`: stub `sleep 30 & echo $! > <file>; wait`; cancel after 200 ms
    → `Err(Cancelled)` within 2 s and `kill -0 <pid from file>` fails.
  - `cancel_before_start_does_not_spawn`: stub touches a marker file → marker absent.
  - `child_has_no_controlling_terminal`: stub `(exec 3</dev/tty) 2>/dev/null && echo tty || echo none`
    → `none`.
  - `streaming_splits_carriage_returns`: stub `printf 'a\rb\n'` → lines `a`, `b`.
  - testutil `bare_and_clone_roundtrip`: push from a clone of a bare repo, second clone sees the commit.
- [ ] **Step 2: Run** `cargo test -p gitlane-core runner` — expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test --workspace` — expect PASS.
- [ ] **Step 5: Commit** `feat(core): runner stdin, env, cancel and own session for every git child`.

---

### Task 3: Working status, operation detection, working diffs

**Files:**
- Create: `crates/gitlane-core/src/status.rs`, `crates/gitlane-core/src/wip.rs`
- Modify: `crates/gitlane-core/src/lib.rs`, `crates/gitlane-core/src/watch.rs`,
  `crates/gitlane-core/src/diff.rs` (make `check_sha`, `parse_numstat` `pub(crate)`)

**Interfaces:**
- Consumes: `GitRunner::run_with`, `RunOptions` (Task 2); `parse_patch`, `unquote_c` (Task 1);
  `FileDiff`, `TooLarge`, `DiffOptions`, `HUGE_DIFF_LINES`, `HUGE_DIFF_BYTES` (diff.rs).
- Produces:
  ```rust
  // status.rs
  #[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
  pub enum WipStatus { Added, Modified, Deleted, Renamed, Copied, TypeChanged, Untracked, Conflicted }
  #[derive(Serialize, Clone, Debug, PartialEq)]
  pub struct WipFile { pub path: String, pub old_path: Option<String>, pub status: WipStatus }
  #[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
  pub enum OperationKind { Merge, Rebase, CherryPick, Revert }
  #[derive(Serialize, Clone, Debug, PartialEq)]
  pub struct Operation { pub kind: OperationKind, pub step: Option<u32>, pub total: Option<u32>, pub head_name: Option<String> }
  #[derive(Serialize, Clone, Debug, PartialEq)]
  pub struct WorkingStatus {
      pub head: Option<String>,      // HEAD sha; None on an unborn branch
      pub branch: Option<String>,    // short name; None when detached
      pub upstream: Option<String>, pub ahead: u32, pub behind: u32,
      pub staged: Vec<WipFile>, pub unstaged: Vec<WipFile>, pub conflicted: Vec<WipFile>,
      pub operation: Option<Operation>,
  }
  pub fn git_dir(runner: &GitRunner, root: &Path) -> Result<PathBuf, GitError>;  // rev-parse --absolute-git-dir
  pub fn operation(git_dir: &Path) -> Option<Operation>;
  pub fn working_status(runner: &GitRunner, root: &Path) -> Result<WorkingStatus, GitError>;
  // wip.rs
  pub const STAGING_DIFF_ARGS: &[&str] = &["--no-ext-diff", "--no-color", "--no-relative",
      "--src-prefix=a/", "--dst-prefix=b/", "-U3"];
  #[derive(Serialize)] pub struct WorkingDiff { #[serde(flatten)] pub diff: FileDiff, pub hash: Option<String> }
  pub fn patch_hash(patch: &[u8]) -> String;   // FNV-1a 64, 16 lowercase hex digits
  pub fn file_patch_bytes(runner: &GitRunner, root: &Path, path: &str, staged: bool) -> Result<Vec<u8>, GitError>;
  pub fn working_diff(runner: &GitRunner, root: &Path, path: &str, old_path: Option<&str>,
                      staged: bool, untracked: bool, opts: DiffOptions) -> Result<WorkingDiff, GitError>;
  ```
  - Status source: `git status --porcelain=v2 -z --branch --untracked-files=all` (Read).
    `1`/`2` records: X ≠ `.` → `staged`, Y ≠ `.` → `unstaged` (letters A M D R C T map to
    `WipStatus`; `2` records carry `old_path`); `u` → `conflicted`; `?` → `unstaged` as
    `Untracked`; `!` ignored. Headers `branch.oid` (`(initial)` → `None`), `branch.head`
    (`(detached)` → `None`), `branch.upstream`, `branch.ab +a -b`. Lists keep git's order.
  - `operation(git_dir)` (the worktree's own git dir): `rebase-merge/` (step `msgnum`, total
    `end`, `head_name` from `head-name` minus `refs/heads/`) or `rebase-apply/` without an
    `applying` file (step `next`, total `last`) → `Rebase`; `MERGE_HEAD` → `Merge`;
    `CHERRY_PICK_HEAD` or `sequencer/` whose `todo` starts with `pick` → `CherryPick`;
    `REVERT_HEAD` or `sequencer/` with `revert` → `Revert`; checked in that order.
  - `file_patch_bytes`: `git --literal-pathspecs diff [--cached] <STAGING_DIFF_ARGS> -- <path>`
    raw stdout. `working_diff` uses the same args (plus `-w` when `ignore_whitespace`; for a
    staged entry with `old_path`, `-M` and both paths); numstat first for the line cap
    (`--numstat -z`), `-\t-` → `binary`; patch bytes over the byte cap → `too_large`.
    Untracked: `git diff --no-index <STAGING_DIFF_ARGS> -- /dev/null <path>` with
    `ok_codes: &[1]`; file size over `HUGE_DIFF_BYTES` → `too_large` without running git.
    `hash` = `patch_hash(raw)` only when not ignoring whitespace, not untracked, no `old_path`,
    not binary, not too large; otherwise `None`.
  - `watch.rs` `classify_git`: `MERGE_HEAD`, `CHERRY_PICK_HEAD`, `REVERT_HEAD`, `rebase-merge/**`,
    `rebase-apply/**`, `sequencer/**` → `Changes::WORKTREE` (`*.lock` still nothing).

- [ ] **Step 1: Write failing tests** (TestRepo):
  - `status_lists_staged_unstaged_untracked`: modified tracked file (unstaged), new staged file,
    untracked `d/u.txt`, deleted tracked file → exact `staged` / `unstaged` vectors (`d/u.txt` as a
    file, `Untracked`).
  - `status_rename_staged`: `git mv a b` → staged `Renamed`, `old_path == Some("a")`.
  - `status_branch_and_ahead_behind`: upstream 2 ahead / 1 behind → values; detached →
    `branch == None`, `head` is the sha.
  - `status_on_unborn_branch`: fresh repo with a staged file → `head == None`, `branch == Some("main")`.
  - `status_conflicted_and_merge_operation`: conflicting merge (`try_git`) → `conflicted == [f]`,
    `operation.kind == Merge`.
  - `operation_rebase_progress`: 2-commit branch rebased onto a conflicting main, stopped at 1 →
    `Rebase`, `step 1`, `total 2`, `head_name == Some("feature")`.
  - `operation_cherry_pick_and_revert`: conflicting cherry-pick → `CherryPick`; conflicting
    revert → `Revert`.
  - `operation_in_linked_worktree`: conflict inside `git worktree add ../wt` → `working_status(wt)`
    reports it; the main worktree reports `None`.
  - `working_diff_unstaged_and_staged`: staged and unstaged edits of one file → different hunks;
    `hash` stable across two calls, different after another edit.
  - `working_diff_untracked_file`: all `Add` lines, `hash == None`.
  - `working_diff_ignore_whitespace_has_no_hash`; `working_diff_too_large_and_binary`
    (6,000-line unstaged change → `too_large.lines == 6000`; NUL byte → `binary`).
  - `working_diff_ignores_hostile_config`: `diff.noprefix=true`, `diff.mnemonicPrefix=true`,
    `color.diff=always`, `diff.external=false` → paths correct, no ESC bytes in the raw patch,
    raw patch starts `diff --git a/`.
  - `working_diff_path_with_tab`: `t\tab.txt` diffable.
  - `watch.rs` `classify_table` gains rows: `.git/MERGE_HEAD`, `.git/CHERRY_PICK_HEAD`,
    `.git/rebase-merge/msgnum`, `.git/sequencer/todo` → worktree; `.git/MERGE_HEAD.lock` → none.
- [ ] **Step 2: Run** `cargo test -p gitlane-core status wip watch` — expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p gitlane-core` — expect PASS.
- [ ] **Step 5: Commit** `feat(core): working status, operation detection, working diffs`.

---

### Task 4: Patch building, staging, discard, commit

**Files:**
- Create: `crates/gitlane-core/src/patch.rs`, `crates/gitlane-core/src/ops.rs`
- Modify: `crates/gitlane-core/src/wip.rs`, `crates/gitlane-core/src/lib.rs`

**Interfaces:**
- Consumes: `LineKind`, `parse_patch` (diff_parse); `file_patch_bytes`, `patch_hash`,
  `STAGING_DIFF_ARGS` (Task 3); `run_with`, `RunOptions`, `CancelToken`, `StreamLine` (Task 2).
- Produces:
  ```rust
  // patch.rs — works on raw bytes only
  pub struct RawLine { pub kind: LineKind, pub bytes: Vec<u8>, pub no_eol: bool }  // no prefix, no '\n'
  pub struct RawHunk { pub old_start: u32, pub new_start: u32, pub section: Vec<u8>, pub lines: Vec<RawLine> }
  pub struct FilePatch { pub header: Vec<u8>, pub hunks: Vec<RawHunk> }   // header = every line before the first @@
  #[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum Direction { Forward, Reverse }
  pub fn split_file_patch(patch: &[u8]) -> Result<FilePatch, String>;     // exactly one file
  pub fn touches_eof(h: &RawHunk) -> bool;                                 // any line with no_eol
  pub fn hunk_patch(fp: &FilePatch, hunk: usize) -> Result<Vec<u8>, String>;
  pub fn lines_patch(fp: &FilePatch, hunk: usize, selected: &[u32], dir: Direction) -> Result<Vec<u8>, String>;
  // wip.rs
  #[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)] pub enum PatchAction { Stage, Unstage, Discard }
  pub const STALE_DIFF: &str = "The diff changed since it was shown; reload it and try again.";
  pub fn stage_files(runner: &GitRunner, root: &Path, paths: &[String]) -> Result<(), GitError>;
  pub fn unstage_files(runner: &GitRunner, root: &Path, paths: &[String]) -> Result<(), GitError>;
  pub fn stage_all(runner: &GitRunner, root: &Path) -> Result<(), GitError>;
  pub fn unstage_all(runner: &GitRunner, root: &Path) -> Result<(), GitError>;
  pub fn discard_files(runner: &GitRunner, root: &Path, paths: &[String]) -> Result<(), GitError>;
  pub fn discard_all(runner: &GitRunner, root: &Path) -> Result<(), GitError>;
  pub fn apply_patch_action(runner: &GitRunner, root: &Path, action: PatchAction, path: &str,
                            hunk: u32, lines: Option<&[u32]>, expected_hash: &str) -> Result<(), GitError>;
  pub fn commit(runner: &GitRunner, root: &Path, message: &str, amend: bool, cancel: &CancelToken,
                on_line: &mut dyn FnMut(StreamLine)) -> Result<(), GitError>;
  // ops.rs
  #[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)] pub enum ResetMode { Soft, Mixed, Hard, Keep }
  #[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
  pub struct RestorePoint { pub label: String, pub before: String, pub after: String, pub branch: Option<String>, pub mode: ResetMode }
  #[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
  #[serde(tag = "kind")]
  pub enum Op {
      StageFiles { paths: Vec<String> }, UnstageFiles { paths: Vec<String> }, StageAll, UnstageAll,
      DiscardFiles { paths: Vec<String> }, DiscardAll,
      Patch { action: PatchAction, path: String, hunk: u32, lines: Option<Vec<u32>>, hash: String },
      Commit { message: String, amend: bool },
  }
  #[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum OpClass { Local, Remote, Both }
  impl Op { pub fn class(&self) -> OpClass; }    // every Task 4 variant: Local
  #[derive(Serialize, Clone, Debug, Default, PartialEq)]
  pub struct OpResult { pub message: Option<String>, pub restore: Option<RestorePoint>, pub open_path: Option<String>, pub skipped: bool }
  pub fn run_op(runner: &GitRunner, root: &Path, op: &Op, cancel: &CancelToken,
                on_line: &mut dyn FnMut(StreamLine)) -> Result<OpResult, GitError>;
  ```
  - **Line indices** (`selected`, the UI's selection) index `RawHunk.lines`, which must match
    `parse_patch`'s `Hunk.lines` one to one (the `\ No newline` marker is not a line; an empty
    line inside a hunk is context, as in the parser).
  - **`lines_patch` rules.** Forward (stage, from the unstaged diff): unselected `Add` dropped,
    unselected `Del` → context. Reverse (unstage from the staged diff; discard from the unstaged
    diff): unselected `Del` dropped, unselected `Add` → context. Selection with no `Add`/`Del`
    → `Err("No changed lines selected")`; out of range → `Err`; `touches_eof` →
    `Err("This hunk changes the end of the file; stage the whole hunk")`. Output = header +
    one hunk whose `old_start`/`new_start` are the original ones and whose counts are recomputed
    (`@@ -s,c +s,c @@<section>`), each line prefix + bytes + `\n`, the no-newline marker kept
    after a kept line that had it.
  - **Git commands.** stage files `git add -A -- <paths>`; unstage files `git restore --staged --
    <paths>` (unborn HEAD: `git rm --cached -r -q -- <paths>`); stage all `git add -A`; unstage
    all `git reset -q` (unborn: `git rm --cached -r -q -- .`); discard files: tracked (per
    `git ls-files -z -- <paths>`) `git restore --worktree -- <tracked>`, the rest
    `git clean -f -q -- <untracked>`; discard all `git restore --worktree -- .` then
    `git clean -f -d -q`. Patch actions re-read the patch with `file_patch_bytes` (Stage,
    Discard: unstaged; Unstage: staged), compare `patch_hash` with `expected_hash`
    (`Err(STALE_DIFF)` as `GitError::Failed { code: None }` on mismatch), build `hunk_patch` /
    `lines_patch`, and pipe it on stdin to: Stage `git apply --cached --recount
    --whitespace=nowarn -`; Unstage `git apply --cached -R --recount --whitespace=nowarn -`;
    Discard `git apply -R --recount --whitespace=nowarn -`. Commit `git commit -F - [--amend]`
    with the message on stdin, streamed, cancellable.
  - `run_op(Commit { amend: true })` returns `restore: Some(RestorePoint { label: "amend",
    before, after, branch: <full ref or None>, mode: Soft })`.

- [ ] **Step 1: Write failing `patch.rs` tests:** `split_roundtrip` (header + hunks re-joined
  equal the input bytes); `line_indices_match_parser` (lengths and kinds equal `parse_patch`'s,
  including an empty context line and a no-newline marker); `forward_line_selection` and
  `reverse_line_selection` (hunk ` a`,`-b`,`-c`,`+B`,`+C`,` d` with lines 1 and 3 selected →
  exact expected bytes for each direction); `no_change_selected_is_error`; `eof_hunk_lines_rejected`.
- [ ] **Step 2: Write failing `wip.rs` / `ops.rs` tests** (TestRepo; results checked with
  `git show :<path>` and file contents):
  - `stage_and_unstage_files`: modified, deleted, untracked, `a b.txt`, `-x.txt` → staged, then unstaged.
  - `stage_hunk_stages_only_that_hunk`: two far-apart edits → after staging hunk 1 the index
    has only the first edit.
  - `stage_selected_lines`, `unstage_selected_lines`, `discard_selected_lines` (worktree
    changes, index untouched), `discard_hunk` — exact resulting contents.
  - `stage_lines_with_hostile_config`: `diff.noprefix`, `diff.mnemonicPrefix`, `color.diff=always`,
    `apply.whitespace=error`, added lines with trailing spaces → staging succeeds, index exact.
  - `stage_hunk_crlf_and_invalid_utf8`: CRLF file with a `0xFF` byte → index bytes exact.
  - `stage_hunk_in_quoted_path`: path `t\tab "q".txt`.
  - `stale_hash_is_rejected`: edit after taking the hash → `Err` with `STALE_DIFF`, index unchanged.
  - `no_eol_hunk_lines_rejected_hunk_ok`.
  - `discard_untracked_and_tracked_files`; `discard_all_keeps_staged`.
  - `commit_and_amend`: message `"Sum\n\nBody"` exact in `git log -1 --format=%B`; amend with a
    newly staged file and new message → one commit containing it; `restore` mode `Soft`,
    `before` = old HEAD, `after` = new HEAD.
  - `commit_streams_hook_output`: `pre-commit` echoing `lint ok` → `on_line` got `lint ok`; hook
    printing `lint failed` and exiting 1 → `Err` containing `lint failed`, HEAD unchanged.
  - `first_commit_on_unborn_branch`; `unstage_on_unborn_branch`;
    `commit_with_nothing_staged_fails_verbatim` (error text is git's).
  - `op_json_shape`: `{"kind":"Patch","action":"Stage","path":"a","hunk":0,"lines":[1,2],"hash":"x"}`
    and `{"kind":"StageAll"}` deserialize; `OpResult::default()` serializes `skipped: false`.
- [ ] **Step 3: Run** `cargo test -p gitlane-core patch wip ops` — expect FAIL.
- [ ] **Step 4: Implement.**
- [ ] **Step 5: Run** `cargo test -p gitlane-core` — expect PASS.
- [ ] **Step 6: Commit** `feat(core): hunk and line staging from git diff, discard, commit`.

---

### Task 5: Op plumbing — write_op, suppression, run_op, op queue and output panel

**Files:**
- Create: `src/ops/useOps.ts`, `src/ops/OpPanel.tsx`, `src/dialogs/confirm.ts`, tests beside them
- Modify: `crates/gitlane-core/src/refs.rs`, `src-tauri/src/session.rs`, `src-tauri/src/commands.rs`,
  `src-tauri/src/lib.rs`, `src/api.ts`, `src/types.ts`, `src/App.tsx`, `src/App.css`

**Interfaces:**
- Consumes: `Op`, `OpClass`, `OpResult`, `run_op` (Task 4); `CancelToken`, `StreamLine` (Task 2);
  `working_status`, `working_diff`, `WorkingStatus`, `WorkingDiff` (Task 3); `Sessions`,
  `RepoSession`, `Refresh`, `RepoChangedEvent`, `AppState`, `blocking`, `runner()` (Phase 1).
- Produces:
  - core `refs.rs`: `pub fn refs_fingerprint(runner: &GitRunner, root: &Path) -> Result<u64, GitError>`
    — hash of `git for-each-ref --format=%(refname)%00%(objectname)` plus
    `git rev-parse --symbolic-full-name HEAD` and `git rev-parse -q --verify HEAD` output (Read).
  - `session.rs`:
    ```rust
    pub const BUSY: &str = "Another operation is still running in this repository.";
    impl Sessions {
        /// Runs `f` with the session's op lock(s) held (Local: `local`; Remote: `remote`;
        /// Both: `remote` then `local`; `try_lock`, else Err(BUSY)), watcher callbacks dropped
        /// meanwhile, then — even when `f` failed — one synchronous refresh with
        /// Changes { refs: true, worktree: true } before returning.
        pub fn write_op<T>(&self, root: &Path, is_open: &dyn Fn(&Path) -> bool, class: OpClass,
                           f: impl FnOnce() -> Result<T, String>) -> Result<T, String>;
    }
    ```
    `RepoSession` gains `busy: AtomicUsize`, `local: Mutex<()>`, `remote: Mutex<()>`,
    `fingerprint: Mutex<Option<u64>>`. Every refresh (watcher-driven and post-op) computes
    `refs_fingerprint` first: unchanged → no rebuild, generation unchanged, emit only if
    `worktree` (`refs: false`); changed → store it, rebuild, emit `refs: true`. Without a runner
    (unit tests) the refresh always rebuilds. Also fix the deferred item: the failed-build slot
    is removed only if it is still the same slot (`Arc::ptr_eq`).
  - Commands (`async` + `spawn_blocking`): `run_op(app: AppHandle, root: String, op_id: u64,
    op: Op) -> Result<OpResult, String>` (registers a `CancelToken` under `op_id` in
    `AppState.ops: Mutex<HashMap<u64, CancelToken>>`, runs `ops::run_op` inside `write_op` with
    `op.class()`, emits each line as Tauri event `op-output`
    `{ root: string, op_id: number, line: string, stderr: boolean }`, removes the token);
    `op_cancel(op_id: u64) -> bool`; `working_status(root) -> WorkingStatus`;
    `working_diff(root, path, old_path: Option<String>, staged: bool, untracked: bool,
    ignore_whitespace: bool, force: bool) -> WorkingDiff`.
  - `api.ts`: `runOp(root, opId, op)`, `opCancel(opId)`, `workingStatus(root)`,
    `workingDiff(root, path, oldPath, staged, untracked, ignoreWhitespace, force)`.
    `types.ts`: TS mirrors `Op` (discriminated union on `kind`, field names as in Rust),
    `PatchAction`, `OpResult`, `RestorePoint`, `ResetMode`, `WorkingStatus`, `WipFile`,
    `WipStatus`, `Operation`, `OperationKind`, `WorkingDiff = FileDiff & { hash: string | null }`,
    `OpOutputEvent`.
  - `src/dialogs/confirm.ts`: `confirmAction(message: string, okLabel: string): Promise<boolean>`
    — plugin-dialog `ask(message, { title: "Gitlane", kind: "warning", okLabel, cancelLabel: "Cancel" })`.
  - `src/ops/useOps.ts`:
    ```ts
    export type OpOutcome = { ok: true; result: OpResult } | { ok: false; error: string; cancelled: boolean };
    export interface RunOpts { stream?: boolean; quietError?: boolean; background?: boolean; label?: string }
    export type RunOp = (op: Op, opts?: RunOpts) => Promise<OpOutcome>;
    export interface OpPanelState { label: string; lines: { text: string; stderr: boolean }[]; running: boolean; error: string | null }
    export function useOps(root: string | null, onError: (message: string) => void):
      { run: RunOp; busy: boolean; panel: OpPanelState | null; cancel: () => void; closePanel: () => void };
    ```
    Ops run strictly one after another (a promise queue); `background` ops bypass the queue and
    never open the panel. Op ids come from a module counter. `stream` opens the panel (label
    `opts.label`), appending `op-output` lines for the current op id (kept to the last 2,000);
    the panel hides 1.5 s after success and stays on failure until closed. A failure calls
    `onError(error)` unless `quietError`. `cancel()` calls `opCancel` for the running op.
  - `<OpPanel state onCancel onClose />`: monospace lines (stderr dimmed), `Cancel` while
    running, error text and `Close` after failure; docked at the bottom of the centre area.
    `App.tsx` creates `useOps(root, setError)` (the existing error banner shows git's error)
    and renders the panel.

- [ ] **Step 1: Write failing Rust tests.**
  - `refs.rs` `fingerprint_changes_with_refs_and_head`: equal on repeat; differs after
    `git branch x`; differs after switching to another branch at the same commit; equal after
    staging a file.
  - `session.rs` (watched sessions as in `refs_change_triggers_rebuild`):
    `write_op_suppresses_watcher_and_refreshes_once` (inside `f`: create 20 branches, commit, then
    sleep 1 s → no event while `f` runs; exactly one `refs: true` event before `write_op` returns;
    no further `refs: true` event in the next 2 s); `stage_op_emits_worktree_without_rebuild`
    (generation unchanged, one event `refs: false, worktree: true`);
    `second_local_op_is_refused_while_one_runs` (`f` blocked on a channel → second call `Err(BUSY)`);
    `remote_op_does_not_block_local_op`; `failed_op_still_refreshes`;
    `external_change_after_op_is_seen` (500 ms after `write_op` returns, `git branch y` from
    TestRepo → `refs: true` event within 3 s); `watcher_refresh_skips_rebuild_when_refs_unchanged`
    (rewrite `.git/HEAD` with identical content → no generation bump).
- [ ] **Step 2: Write failing UI tests** `src/ops/useOps.test.tsx`: `ops_run_one_at_a_time`
  (second `runOp` not called until the first resolves); `stream_op_shows_panel_with_lines`
  (mocked `op-output` events for the current id appear, other ids ignored);
  `cancel_calls_opCancel_with_current_id`; `failure_calls_onError_unless_quiet`;
  `background_bypasses_queue`. `OpPanel.test.tsx`: Cancel shown while running, Close after failure.
- [ ] **Step 3: Run** `cargo test --workspace && pnpm test` — expect FAIL.
- [ ] **Step 4: Implement** and register the commands in `lib.rs`.
- [ ] **Step 5: Run** `cargo test --workspace && pnpm test && pnpm build` — expect PASS.
- [ ] **Step 6: Commit** `feat: write ops with watcher suppression, op queue and output panel`.

---

### Task 6: WIP row, WIP panel and commit box

**Files:**
- Create: `src/wip/useWorkingStatus.ts`, `src/wip/WipPanel.tsx`, `src/wip/WipFileList.tsx`,
  `src/wip/CommitBox.tsx`, tests beside them
- Modify: `src/graph/GraphPane.tsx`, `src/graph/GraphPane.test.tsx`, `src/App.tsx`,
  `src/App.test.tsx`, `src/App.css`

**Interfaces:**
- Consumes: `workingStatus`, `commitDetails`, `openInEditor`, `revealInFinder` (api);
  `useOps`, `RunOp`, `confirmAction` (Task 5); `useVirtualRows`, `showContextMenu` (Phase 1);
  types `WorkingStatus`, `WipFile`, `Op`.
- Produces:
  - `useWorkingStatus(root: string | null, onError: (m: string) => void): { status: WorkingStatus | null; version: number }`
    — loads on root change and on every `repo-changed` for that root (refs or worktree);
    latest-wins; `version` increments per applied load (Task 7 uses it as the diff reload key).
  - `GraphPane` prop `wip?: { label: string; selected: boolean; onSelect: () => void } | null`:
    a fixed row above the scrolling list (`role="button"`, hollow node, `WIP` pill, `label`);
    App's label is `N changes` (staged + unstaged + conflicted) or `Working copy clean`.
  - App selection: `wipSelected: boolean` beside `selectedSha` — selecting WIP clears
    `selectedSha` and vice versa; the details panel shows `<WipPanel>` when `wipSelected`.
  - `<WipFileList files: WipFile[] kind: "unstaged" | "staged" | "conflicted" selectedPath
    onOpen(file) onAction?(file) actionLabel? onContext(file) />`: status letter (Untracked
    `U`, Conflicted `!`), path (`old → new` for renames), hover action button; virtualized
    (row height 22 px).
  - `<CommitBox root head: string | null stagedCount busy onCommit(message, amend) />`: summary
    input, description textarea, `Amend previous commit` checkbox; button
    `Commit changes to N files` / `Amend previous commit`; disabled when the summary is empty,
    `busy`, or nothing staged and not amending; ⌘Enter commits; ticking Amend with an empty
    summary fills summary/description from `commitDetails(root, head).message`; message =
    summary, plus `"\n\n" + description` when the description is not blank; cleared after
    success, kept after failure; draft kept per root for the app's lifetime (module `Map`).
  - `<WipPanel root status ops: { run: RunOp; busy: boolean } onOpenFile(file: WipFile, staged: boolean) onError />`:
    sections `Unstaged (n)` with `Stage all` and `Discard all…`, `Staged (n)` with
    `Unstage all`, `Conflicted (n)` (only when non-empty; note "Resolve these in your editor or
    terminal, then stage them"), then `<CommitBox>`. Row actions: Stage → `StageFiles`,
    Unstage → `UnstageFiles`. Right-click a file → `Open in editor`, `Reveal in Finder`,
    `Copy path`, and for unstaged files `Discard changes…`. Discard asks
    `confirmAction("Discard changes to <path>? This can't be undone.", "Discard")`; Discard all
    asks `Discard all unstaged changes and delete N untracked files? Staged changes are kept.
    This can't be undone.`. Commit runs `{ kind: "Commit", message, amend }` with
    `stream: true, label: "Commit"`. `onOpenFile` is wired to the diff in Task 7 (until then App
    passes a no-op).

- [ ] **Step 1: Write failing tests.**
  - `useWorkingStatus.test.tsx`: reloads on `repo-changed` with `worktree: true, refs: false` for
    the root; ignores other roots; a late reply for an old root is dropped.
  - `GraphPane.test.tsx` `wip_row_shows_label_and_selects`.
  - `WipPanel.test.tsx`: counts per section; Stage on a row runs `{kind:"StageFiles",paths:[p]}`;
    `Stage all` → `StageAll`; Unstage → `UnstageFiles`; Discard runs `DiscardFiles` only after
    `confirmAction` resolves true; conflicted note shown.
  - `CommitBox.test.tsx`: disabled states; ⌘Enter calls `onCommit("Sum\n\nBody", false)`; Amend with
    empty summary prefills from `commitDetails`; success clears, failure keeps the text.
  - `App.test.tsx` `wip_selection_swaps_details`: clicking WIP shows the WIP panel, selecting a
    commit shows `CommitDetails`.
- [ ] **Step 2: Run** `pnpm test` — expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `pnpm test && pnpm build` — expect PASS.
- [ ] **Step 5: Manual check** on a throwaway repo with `pnpm tauri dev`: edit a file in a terminal
  → WIP label updates within about a second; stage, unstage, commit; a `pre-commit` hook that
  prints and sleeps 5 s streams into the panel while the graph still scrolls.
- [ ] **Step 6: Commit** `feat(ui): WIP row, WIP panel and commit box`.

---

### Task 7: Working diffs with hunk and line actions

**Files:**
- Create: `src/diff/selection.ts`, `src/diff/selection.test.ts`
- Modify: `src/diff/DiffView.tsx`, `src/diff/DiffView.test.tsx`, `src/App.tsx`,
  `src/App.test.tsx`, `src/App.css`

**Interfaces:**
- Consumes: `workingDiff`, `fileDiff` (api); `RunOp`, `confirmAction` (Task 5);
  `useWorkingStatus().version`, `WipPanel.onOpenFile` (Task 6); `Op` `Patch` variant (Task 4).
- Produces:
  - `export type DiffSource = { kind: "commit"; sha: string; parent: number | null; file: FileChange } | { kind: "wip"; file: WipFile; staged: boolean };`
  - `<DiffView root source: DiffSource onClose run?: RunOp reloadKey?: number />` replaces the
    `sha` / `parent` / `file` props (App and the existing tests move to `source`). WIP sources
    load `workingDiff(root, path, old_path, staged, status === "Untracked", ignoreWs, force)` and
    reload when `reloadKey` changes (keeping scroll; clearing the selection when `hash` changed).
    The toolbar shows `Unstaged` / `Staged` after the path.
  - Hunk bar (both modes, WIP only): unstaged → `Stage hunk`, `Discard hunk…`; staged →
    `Unstage hunk`; with lines selected in that hunk the labels become `Stage N lines`,
    `Discard N lines…`, `Unstage N lines`. Each runs `{ kind: "Patch", action, path, hunk,
    lines: number[] | null, hash }`; discards confirm first (`Discard this hunk? This can't be
    undone.` / `Discard N selected lines? This can't be undone.`). After any action (success or
    failure) the diff reloads; when it has no hunks left it shows `No changes`.
  - Disabled with a `title`: all hunk/line actions when `hash === null` (`Hunk staging isn't
    available for this file` — or, when *Ignore whitespace* is on, `Turn off Ignore whitespace to
    stage hunks or lines`); line selection when the hunk has a line with `no_eol`
    (`This hunk changes the end of the file; stage the whole hunk`).
  - `selection.ts`: `export interface LineSelection { hunk: number; lines: number[]; anchor: number }`
    and `toggleLine(sel: LineSelection | null, hunk: number, line: number, shift: boolean, lines: DiffLine[]): LineSelection | null`
    — only `Add`/`Del` lines are selectable; click toggles one line; shift-click selects the
    changed lines between `anchor` and `line`; a click in another hunk starts a new selection;
    empty → `null`. Selection happens by clicking a changed line's gutter in **unified** mode.
  - App: `diff` state becomes `{ source: DiffSource } | null`; WIP files open with
    `{ kind: "wip", file, staged }`; the WIP diff gets `run={ops.run}` and
    `reloadKey={status version}`.

- [ ] **Step 1: Write failing tests.**
  - `selection.test.ts`: toggle on/off; shift-range skips context lines; click in another hunk
    resets; context line click → unchanged.
  - `DiffView.test.tsx`: WIP unstaged calls `workingDiff(…, false, false, false, false)`; `Stage hunk`
    runs `Patch` with `action: "Stage", hunk: 0, lines: null, hash`; selecting two lines →
    `Stage 2 lines` with their indices; staged source shows only `Unstage hunk`; `Discard hunk…`
    runs nothing when the confirm is declined; `hash: null` disables the buttons with the title;
    a `no_eol` hunk ignores gutter clicks; `failed_action_reloads_diff` (`run` resolves
    `{ok:false}` → `workingDiff` called again); `reloadKey` change refetches; the existing commit
    tests pass with `source`.
  - `App.test.tsx`: `WipPanel.onOpenFile` opens `DiffView` with the WIP source.
- [ ] **Step 2: Run** `pnpm test` — expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `pnpm test && pnpm build` — expect PASS.
- [ ] **Step 5: Manual check** on a throwaway repo: stage one hunk and two lines of a file with
  three hunks; compare with `git diff --cached` in a terminal; unstage a line; discard a hunk.
- [ ] **Step 6: Commit** `feat(ui): working diffs with hunk and line staging`.

---

### Task 8: Fetch, pull, push, force-push, auto-fetch

**Files:**
- Create: `crates/gitlane-core/src/remote.rs`, `src/toolbar/Toolbar.tsx`,
  `src/toolbar/useAutoFetch.ts`, tests beside them
- Modify: `crates/gitlane-core/src/ops.rs`, `crates/gitlane-core/src/lib.rs`,
  `src-tauri/src/commands.rs`, `src/types.ts`, `src/App.tsx`, `src/App.css`

**Interfaces:**
- Consumes: `run_with`, `CancelToken` (Task 2); `Op`, `OpClass`, `run_op`, `OpResult` (Task 4);
  `write_op`, `BUSY` (Task 5); `RunOp`, `confirmAction` (Task 5); `WorkingStatus` (Task 3);
  `showContextMenu` (Phase 1).
- Produces:
  ```rust
  #[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)] pub enum PullMode { Default, Merge, Rebase, FfOnly }
  // runner: &GitRunner, root: &Path, cancel: &CancelToken, on_line: &mut dyn FnMut(StreamLine)
  pub fn fetch(runner, root, cancel, on_line) -> Result<(), GitError>;            // git fetch --all --prune
  pub fn pull(runner, root, mode: PullMode, cancel, on_line) -> Result<(), GitError>;
  pub fn push_remote(runner: &GitRunner, root: &Path) -> Result<String, GitError>;
  pub fn push(runner, root, force: bool, cancel, on_line) -> Result<String, GitError>;  // toast text
  pub fn auth_hint(stderr: &str) -> Option<&'static str>;
  // new Op variants
  Fetch { background: bool },   // class Remote
  Pull { mode: PullMode },      // class Both
  Push { force: bool },         // class Remote
  ```
  - Pull: `Default` → `git pull`; `Merge` → `git pull --no-rebase`; `Rebase` →
    `git pull --rebase`; `FfOnly` → `git pull --ff-only`.
  - Push: detached HEAD → `Err("You are not on a branch. Create a branch first, then push.")`.
    With an upstream → `git push` (`--force-with-lease` when `force`), message
    `Pushed <branch>`; without → `push_remote` = `remote.pushDefault`, else `origin` if it
    exists, else the only remote; none → `Err("No remote to push to. Add one in the terminal
    (git remote add origin <url>).")`; several without `origin` → `Err("Several remotes and no
    origin; set remote.pushDefault in the terminal.")`; runs `git push -u <remote> <branch>`,
    message `Pushed <branch> to <remote> and set it as upstream`.
  - `auth_hint` matches (case-insensitive) `permission denied (publickey`,
    `terminal prompts disabled`, `could not read username`, `could not read password`,
    `authentication failed`, `host key verification failed`, `passphrase` → `"Git could not
    authenticate. Run the same command once in Terminal (it can ask for your passphrase or
    password), then try again."`. `run_op` appends `"\n\n" + hint` to the error of
    Fetch / Pull / Push (and later remote ops) when it matches.
  - `commands.rs` `run_op`: `Fetch { background: true }` that gets `Err(BUSY)` returns
    `Ok(OpResult { skipped: true, .. })`.
  - `useAutoFetch(root: string | null, minutes: number, fetch: () => Promise<OpOutcome>): { lastError: string | null }`
    — interval `minutes * 60_000` when `minutes > 0`; restarts on root/minutes change; skips a
    tick while the previous background fetch is still running; success clears `lastError`.
  - `<Toolbar root status ops toast />` (row under the tab strip): **Fetch** (click → `Fetch
    {background:false}` streamed; ▾ native menu `Auto-fetch: Off / Every minute / Every 5 minutes /
    Every 15 minutes`, checked item marked `✓`; `localStorage` `gitlane.fetch.minutes`, default
    `1`; red dot + `title` when the last background fetch failed); **Pull** (click pulls with the
    stored mode; ▾ `Pull (repo default)`, `Pull (merge)`, `Pull (rebase)`, `Pull (fast-forward only)`
    — choosing stores `gitlane.pull.mode` and pulls; badge `↓behind`); **Push** (click → `Push
    {force:false}` streamed; ▾ `Force push (with lease)…` → confirm `Force push <branch>? This
    overwrites <upstream> on the remote if nobody else pushed since your last fetch.`; badge
    `↑ahead`). Background fetches use `{ background: true, quietError: true }`.
  - Toasts: `toast(text: string, action?: { label: string; run: () => void })` in App (an action
    toast stays 8 s). Push failure whose error contains `[rejected]` and `non-fast-forward` →
    toast `Push was rejected.` with action `Force push…` (same confirm, then `Push {force:true}`);
    containing `fetch first` → toast `The remote has commits you don't have. Pull first.`.
    Successful ops with `result.message` toast it.

- [ ] **Step 1: Write failing Rust tests** (bare `TestRepo` remote, clones by path):
  - `fetch_prunes_deleted_remote_branch`: branch pushed then deleted on the remote by another
    clone → after `fetch`, `refs/remotes/origin/<b>` is gone.
  - `pull_modes`: divergent history → `FfOnly` fails with git's text; `Rebase` leaves linear
    history; `Merge` creates a merge commit; `Default` with `pull.rebase=true` rebases.
  - `push_sets_upstream_when_missing` (`branch.<b>.remote == origin` afterwards);
    `push_uses_only_remote_when_no_origin` (remote named `upstream`);
    `push_without_remote_fails_clearly`; `push_detached_head_fails_clearly`.
  - `force_push_with_lease_overwrites`; `force_with_lease_refuses_stale` (another clone pushes
    after our last fetch → force push fails, remote unchanged).
  - `auth_hint_patterns`; `fetch_failure_is_verbatim` (remote URL a missing path → stderr shown).
  - `cancel_stops_hung_fetch`: `core.sshCommand = "sleep 30 #"`, remote `ssh://example.invalid/x`,
    cancel after 300 ms → `Err(Cancelled)` within 2 s.
- [ ] **Step 2: Write failing UI tests.** `Toolbar.test.tsx`: Push click runs `{kind:"Push",force:false}`
  with `stream: true`; a non-fast-forward failure toasts with `Force push…`, which after confirm
  runs `force: true`; choosing `Pull (rebase)` stores the mode and runs `{kind:"Pull",mode:"Rebase"}`;
  badges show ahead/behind. `useAutoFetch.test.tsx` (fake timers): 1 minute → background fetch at
  60 s; 0 → none; root change restarts; failure sets `lastError`, success clears it.
- [ ] **Step 3: Run** `cargo test --workspace && pnpm test` — expect FAIL.
- [ ] **Step 4: Implement.**
- [ ] **Step 5: Run** `cargo test --workspace && pnpm test && pnpm build` — expect PASS.
- [ ] **Step 6: Manual check** with a throwaway clone of team-repo whose `origin` is re-pointed to a
  local bare copy (`git clone --bare ~/code/team-repo <scratch>/team-repo-remote.git`): commit, Push,
  Fetch, Pull in each mode; leave it idle 2 minutes and see background fetches in the log.
- [ ] **Step 7: Commit** `feat: fetch, pull, push, force-push with lease, auto-fetch`.

---

### Task 9: Branch, stash and tag operations (core)

**Files:**
- Create: `crates/gitlane-core/src/branch.rs`
- Modify: `crates/gitlane-core/src/ops.rs`, `crates/gitlane-core/src/refs.rs`,
  `crates/gitlane-core/src/lib.rs`, `src/types.ts`

**Interfaces:**
- Consumes: `run_with`, `RunOptions` (Task 2); `Op`, `run_op`, `OpResult`, `auth_hint` (Tasks 4, 8);
  `check_sha` (diff.rs); `StashEntry` (refs.rs).
- Produces:
  - `refs.rs`: `pub fn stash_list(runner: &GitRunner, root: &Path) -> Result<Vec<StashEntry>, GitError>` (the
    existing private `stashes`, made public).
  - `branch.rs`: `pub fn check_branch_name(runner, root, name) -> Result<(), GitError>` (rejects
    empty or leading `-` with `Err("Invalid branch name: <name>")`, then
    `git check-ref-format --branch <name>`); `pub fn check_tag_name(runner, root, name)` (same,
    via `git check-ref-format refs/tags/<name>`); one function per op below.
  - New `Op` variants (TS mirrors in `types.ts`) and their git commands; class Local unless noted:

    | variant | git |
    |---|---|
    | `Checkout { name }` | `git switch <name>` |
    | `CheckoutRemote { remote, name }` (`name` like `origin/feature/x`) | local branch whose upstream is `name` → `git switch <it>`; else local `<branch>` (`name` minus `<remote>/`) exists → `git switch <branch>`; else `git switch -c <branch> --track <name>`; message `Checked out <branch>` |
    | `CreateBranch { name, start: Option<String>, checkout: bool }` | `git switch -c <name> [<start>]` / `git branch <name> [<start>]`; `start` must be a sha |
    | `RenameBranch { old, new }` | `git branch -m <old> <new>` |
    | `DeleteBranch { name, force }` | `git branch -d` / `-D <name>` |
    | `SetUpstream { branch, upstream: Option<String> }` | `git branch --set-upstream-to=<upstream> <branch>` / `git branch --unset-upstream <branch>` |
    | `DeleteRemoteBranch { remote, branch }` (Remote) | `git push <remote> --delete <branch>` |
    | `StashSave { message: Option<String> }` | `git stash push -u [-m <message>]` |
    | `StashApply { sha }`, `StashPop { sha }`, `StashDrop { sha }` | resolve `stash@{n}` from `stash_list` by sha (missing → `Err("That stash no longer exists.")`), then `git stash apply` / `pop` / `drop stash@{n}` |
    | `CreateTag { name, sha, message: Option<String> }` | `git tag <name> <sha>`; with a message `git tag -a <name> -F - <sha>` (message on stdin) |
    | `DeleteTag { name }` | `git tag -d <name>` |
  - Names are validated before git runs; every sha with `check_sha`.

- [ ] **Step 1: Write failing tests** (TestRepo; remote ones with a bare remote):
  `checkout_local_branch`; `checkout_dirty_conflict_fails_verbatim`;
  `checkout_remote_creates_tracking_branch` (upstream `origin/feature/x`, local `feature/x`);
  `checkout_remote_switches_to_existing_tracking_branch` (existing local `fx` tracking it);
  `checkout_remote_switches_to_same_name_local`; `create_branch_at_sha_with_and_without_checkout`;
  `branch_name_starting_with_dash_rejected` (git never runs: no branch created);
  `invalid_branch_name_rejected` (`a..b`); `rename_branch`; `delete_unmerged_needs_force`
  (`-d` fails with git's "not fully merged" text, `force` succeeds); `set_and_unset_upstream`;
  `delete_remote_branch`; `stash_save_includes_untracked_and_apply_pop_drop_by_sha`
  (two stashes, drop the older one by sha → the newer one remains); `stash_gone_is_reported`;
  `create_plain_and_annotated_tags` (`git cat-file -t` → `commit` / `tag`, annotated message exact);
  `delete_tag`; `names_with_slashes_and_unicode` (`feature/Ức-1`).
- [ ] **Step 2: Run** `cargo test -p gitlane-core branch` — expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test --workspace` — expect PASS.
- [ ] **Step 5: Commit** `feat(core): branch, stash and tag operations`.

---

### Task 10: Side panel actions, prompts, toolbar Branch / Stash / Pop

**Files:**
- Create: `src/dialogs/InputDialog.tsx`, `src/sidebar/refMenus.ts`, tests beside them
- Modify: `src/sidebar/SidePanel.tsx`, `src/sidebar/SidePanel.test.tsx`,
  `src/sidebar/useSidePanelData.ts`, `src/toolbar/Toolbar.tsx`, `src/toolbar/Toolbar.test.tsx`,
  `src/App.tsx`, `src/App.css`

**Interfaces:**
- Consumes: Task 9 `Op` variants; `RunOp`, `OpOutcome`, `confirmAction` (Task 5); `toast` with
  action (Task 8); `showContextMenu`, `MenuEntry` (Phase 1); `SidePanelData`, `LocalBranch`,
  `RemoteBranch`, `TagRef`, `StashEntry`.
- Produces:
  - `InputDialog.tsx`:
    ```ts
    export interface PromptField { name: string; label: string; initial?: string; placeholder?: string; multiline?: boolean; optional?: boolean }
    export interface PromptSpec { title: string; fields: PromptField[]; checkbox?: { name: string; label: string; initial: boolean }; okLabel: string }
    export type PromptValues = Record<string, string | boolean>;
    export type Prompt = (spec: PromptSpec) => Promise<PromptValues | null>;
    export function usePrompt(): { prompt: Prompt; host: JSX.Element | null };
    ```
    Modal over the app: first field focused; Enter submits (not in a multiline field); Esc and
    Cancel resolve `null`; OK disabled while a non-optional field is blank; values trimmed
    (multiline values keep inner newlines).
  - `refMenus.ts`:
    ```ts
    export interface RefMenuCtx { run: RunOp; prompt: Prompt; confirm: (message: string, okLabel: string) => Promise<boolean>; toast: (text: string) => void }
    export function localBranchMenu(b: LocalBranch, ctx: RefMenuCtx): MenuEntry[];
    export function remoteBranchMenu(b: RemoteBranch, ctx: RefMenuCtx): MenuEntry[];
    export function tagMenu(t: TagRef, ctx: RefMenuCtx): MenuEntry[];
    export function stashMenu(s: StashEntry, ctx: RefMenuCtx): MenuEntry[];
    export function checkoutLocal(b: LocalBranch, ctx: RefMenuCtx): Promise<void>;
    export function checkoutRemote(b: RemoteBranch, ctx: RefMenuCtx): Promise<void>;
    ```
    Local: `Check out` (disabled on the HEAD branch), `Create branch here…` (prompt `Branch name`
    + checkbox `Check out` default true → `CreateBranch { start: b.sha }`), `Rename…` (initial =
    name), `Set upstream…` (initial `b.upstream ?? "origin/" + b.name`), `Unset upstream` (only
    with an upstream), `Delete…` (disabled on HEAD; confirm `Delete branch <name>?`; on an error
    containing `not fully merged` → confirm `<name> is not fully merged. Delete it anyway? Its
    commits may become unreachable.` → `force: true`, the first error suppressed with
    `quietError`). Remote: `Check out`, `Delete from <remote>…` (confirm `Delete <name> from
    <remote>? This deletes the branch on the server.`). Tag: `Delete tag…` (confirm). Stash:
    `Apply`, `Pop`, `Drop…` (confirm `Drop <stash name>? This can't be undone.`).
  - `SidePanel` new props: `onLocalMenu(b)`, `onRemoteMenu(b)`, `onTagMenu(t)`, `onStashMenu(s)`
    (right-click), `onLocalOpen(b)`, `onRemoteOpen(b)` (double-click). Deferred fix: a failed load
    shows the error with `Retry` instead of staying on `Loading…` (`useSidePanelData` returns
    `{ data, error, retry }`).
  - Toolbar additions: `Branch` (prompt name + `Check out` checkbox → `CreateBranch { start:
    null }`), `Stash` (prompt optional `Message` → `StashSave`), `Pop` (pops the newest stash by
    its sha; disabled when there is none). Toolbar gains props `stashes: StashEntry[]` and
    `prompt: Prompt`.

- [ ] **Step 1: Write failing tests:** `InputDialog.test.tsx` (Enter submits trimmed values, Esc
  → `null`, OK disabled when a required field is blank, checkbox value returned);
  `refMenus.test.ts` (labels and enabled states for HEAD vs other branch; `Create branch here…`
  runs `CreateBranch` with the prompt values; delete flow with the second confirm and `force`;
  remote delete confirm text; stash drop runs `StashDrop {sha}` only after confirm);
  `SidePanel.test.tsx` (double-click remote → `onRemoteOpen`; right-click local → `onLocalMenu`;
  failed load shows `Retry` and retry reloads); `Toolbar.test.tsx` (`Branch` → `CreateBranch`,
  `Pop` disabled without stashes).
- [ ] **Step 2: Run** `pnpm test` — expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `pnpm test && pnpm build` — expect PASS.
- [ ] **Step 5: Manual check** on the throwaway team-repo clone: double-click a remote branch → local
  tracking branch checked out; again on another → existing branch reused; stash with an untracked
  file, pop it; delete an unmerged branch through the second confirm.
- [ ] **Step 6: Commit** `feat(ui): branch, remote branch, tag and stash actions`.

---

### Task 11: Commit-menu operations, continue/skip/abort, restore previous HEAD (core)

**Files:**
- Create: `crates/gitlane-core/src/history.rs`
- Modify: `crates/gitlane-core/src/ops.rs`, `crates/gitlane-core/src/lib.rs`,
  `src-tauri/src/commands.rs`, `src-tauri/src/lib.rs`, `src/api.ts`, `src/types.ts`

**Interfaces:**
- Consumes: `operation`, `git_dir`, `OperationKind` (Task 3); `Op`, `run_op`, `OpResult`,
  `RestorePoint`, `ResetMode` (Task 4); `check_branch_name` (Task 9); `check_sha`.
- Produces:
  - New `Op` variants (all Local) and commands:

    | variant | git |
    |---|---|
    | `CheckoutDetached { sha }` | `git switch --detach <sha>` |
    | `CreateWorktree { path, sha, branch: Option<String> }` | `path` absolute and missing (or an empty dir) else `Err`; `git worktree add -b <branch> <path> <sha>` or `git worktree add --detach <path> <sha>`; `open_path = path` |
    | `CherryPick { sha }` | `git cherry-pick [-m 1] <sha>` (`-m 1` when the commit has ≥ 2 parents) |
    | `Revert { sha }` | `git revert --no-edit [-m 1] <sha>` |
    | `Reset { sha, mode }` | `git reset --soft` / `--mixed` / `--hard <sha>`; `Keep` → `Err` |
    | `Continue`, `Skip`, `Abort` | from `operation(git_dir)`: `git merge|rebase|cherry-pick|revert --continue|--skip|--abort`; none → `Err("No merge, rebase, cherry-pick or revert is in progress.")`; Merge + Skip → `Err("A merge can't be skipped.")` |
    | `Restore { point: RestorePoint }` | HEAD's branch (`git symbolic-ref -q HEAD`, `None` if detached) must equal `point.branch` and `rev-parse HEAD` must equal `point.after`, else `Err("HEAD has moved since the <label>; nothing was restored.")`; then `git reset --<mode> <before>`; message `Restored <branch short name or HEAD> to <before[..7]>` |
  - Restore points on success (`before` = HEAD before, `after` = HEAD after, `branch` = full ref or
    `None`): `Reset` → label `reset to <sha7>`, mode Soft→Soft, Mixed→Mixed, Hard→Keep;
    `CherryPick` → `cherry-pick of <sha7>`, Keep; `Revert` → `revert of <sha7>`, Keep. A
    cherry-pick / revert that stops on a conflict returns git's error and no restore point.
  - `pub fn format_patch(runner: &GitRunner, root: &Path, sha: &str) -> Result<Vec<u8>, GitError>`
    (`git format-patch -1 --stdout <sha>`, Read). Command `create_patch(root, sha, dest: String)
    -> Result<(), String>` writes the bytes to `dest` (no `write_op`: the repo is untouched).
    `api.ts`: `createPatch(root, sha, dest)`.

- [ ] **Step 1: Write failing tests** (TestRepo):
  `reset_soft_mixed_hard` (HEAD, index and worktree each as git defines) and
  `restore_after_each_reset` (state equals the pre-reset state: soft and mixed exactly; hard with
  a later untouched worktree via `--keep`); `restore_refused_after_head_moved` (commit from the
  terminal → `Err`, HEAD unchanged); `restore_refused_after_branch_switch`;
  `cherry_pick_and_restore`; `cherry_pick_merge_uses_first_parent`;
  `cherry_pick_conflict_leaves_operation_and_no_restore_point`;
  `continue_after_resolving_conflict` (write the resolution, `git add`, `Continue` → no operation,
  commit present; no editor opened — finishes without input);
  `skip_and_abort_cherry_pick`; `revert_no_editor` (completes, message `Revert "…"`);
  `terminal_rebase_conflict_detected_and_aborted` (rebase started with `try_git` → `Abort` →
  original branch tip restored); `merge_skip_is_refused`; `create_worktree_with_branch_and_detached`;
  `create_worktree_existing_path_refused`; `checkout_detached`;
  `format_patch_starts_with_from_line` (output starts `From <sha>`).
- [ ] **Step 2: Run** `cargo test -p gitlane-core history` — expect FAIL.
- [ ] **Step 3: Implement**; register `create_patch`.
- [ ] **Step 4: Run** `cargo test --workspace && pnpm build` — expect PASS.
- [ ] **Step 5: Commit** `feat(core): commit-menu operations, continue/skip/abort, restore previous HEAD`.

---

### Task 12: Commit menu, operation banner, restore toast

**Files:**
- Create: `src/graph/commitMenu.ts`, `src/graph/commitMenu.test.ts`,
  `src/banner/OperationBanner.tsx`, `src/banner/OperationBanner.test.tsx`
- Modify: `src/menu.ts`, `src/graph/GraphPane.tsx`, `src/graph/GraphPane.test.tsx`,
  `src/App.tsx`, `src/App.test.tsx`, `src/App.css`

**Interfaces:**
- Consumes: Task 11 `Op` variants and `createPatch`; Task 9 `CreateBranch`, `CreateTag`;
  `RunOp`, `OpOutcome`, `confirmAction` (Task 5); `Prompt` (Task 10); `toast` with action
  (Task 8); `WorkingStatus`, `Operation`, `RestorePoint` types; `openRepoTab` (api);
  plugin-dialog `save`; clipboard `writeText`.
- Produces:
  - `menu.ts`: `MenuEntry` gains optional `items?: MenuEntry[]` (native submenu) and
    `separator?: boolean` (`action` optional for those).
  - `commitMenu.ts`:
    ```ts
    export interface CommitMenuCtx {
      root: string; status: WorkingStatus | null; restore: RestorePoint | null;
      run: RunOp; prompt: Prompt; confirm: (m: string, ok: string) => Promise<boolean>;
      toast: (text: string) => void; savePatch: (sha: string, summary: string) => Promise<void>;
      copy: (text: string) => void;
    }
    export function commitMenu(row: GraphRow, ctx: CommitMenuCtx): MenuEntry[];
    ```
    Items in order: `Restore previous state (<label>)` (only when `restore` and
    `status.head === restore.after`), separator, `Checkout this commit` (`CheckoutDetached`),
    `Create branch here…`, `Create worktree from this commit…` (prompt `Folder` with initial
    `<parent of root>/<repo name>-<sha7>` and optional `New branch`), `Cherry-pick commit`,
    `Revert commit`, `Reset <branch or HEAD> to this commit` ▸ `Soft` / `Mixed` / `Hard…`
    (Hard confirms `Hard reset <branch> to <sha7>? Uncommitted changes will be lost.`),
    separator, `Create patch from commit…`, `Create tag here…`, `Create annotated tag here…`
    (prompt name + multiline message), separator, `Copy commit SHA`. While
    `status.operation` is set, every item except `Copy commit SHA` and `Create patch…` is
    disabled. `Cherry-pick` / `Revert` / `Continue` / `Skip` run with `stream: true`.
  - `GraphPane` prop `rowMenu?: (row: GraphRow) => MenuEntry[]` (default: the Phase 1
    `Copy commit SHA` menu).
  - `<OperationBanner op: Operation conflicted: number busy onContinue onSkip onAbort />` below
    the toolbar: `Rebase in progress (step 2 of 5) on feature` / `Merge in progress` /
    `Cherry-pick in progress` / `Revert in progress`; with conflicts `N conflicted files — resolve
    them in your editor or terminal, stage them, then Continue.`; buttons `Continue`, `Skip`
    (not for Merge), `Abort…` (confirm `Abort the <kind lowercased>? Its changes so far are
    undone.`); buttons disabled while `busy`.
  - App: `restorePoints: Record<root, RestorePoint>`; every successful `OpResult` with `restore`
    stores it and toasts `<label> done.` with action `Restore previous state` (runs `Restore
    { point }` with `stream: false`); a `CreateWorktree` result with `open_path` opens it via
    `openRepoTab`; `savePatch` uses `save({ defaultPath: "<sha7>-<summary slug, max 40>.patch",
    filters: [{ name: "Patch", extensions: ["patch"] }] })` then `createPatch`.

- [ ] **Step 1: Write failing tests:** `commitMenu.test.ts` (restore item only when valid and
  runs `Restore`; Reset submenu labels use the branch name and `HEAD` when detached; `Hard…` runs
  nothing when declined; worktree prompt default path; operation in progress disables items;
  annotated tag runs `CreateTag` with the message); `OperationBanner.test.tsx` (texts per kind,
  no Skip for Merge, Abort confirm); `GraphPane.test.tsx` (`rowMenu` used on right-click);
  `App.test.tsx` (`restore` in a result → toast action runs `Restore {point}`; `open_path` →
  `openRepoTab`).
- [ ] **Step 2: Run** `pnpm test` — expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `pnpm test && pnpm build` — expect PASS.
- [ ] **Step 5: Manual check** on the throwaway team-repo clone: reset hard two commits back then
  `Restore previous state`; cherry-pick a commit and restore; start `git rebase -i` in a terminal
  that stops on a conflict → banner appears with step counts → Abort.
- [ ] **Step 6: Commit** `feat(ui): commit menu, operation banner, restore previous state`.

---

### Task 13: Phase 2 check — memory (idle and peak) and owner checklist

**Files:**
- Modify: `src-tauri/src/commands.rs`, `src-tauri/src/lib.rs`, `src/api.ts`, `src/App.tsx`,
  `src/App.test.tsx`, `scripts/measure-memory.mjs`, `docs/measurements.md`

**Interfaces:**
- Consumes: `report_perf`, `GITLANE_PERF` lines (Phase 1); `DiffView`, `DiffSource` (Task 7);
  `scripts/lib/footprint.mjs`.
- Produces:
  - Command `perf_diff_target() -> Option<(String, String)>`: parses env `GITLANE_PERF_DIFF` =
    `<sha>:<path>` (split at the first `:`). `api.ts`: `perfDiffTarget()`.
  - App: when a target is set, 5 s after the graph's first paint it selects the commit, opens
    `DiffView` with that file and `force: true` (DiffView gains an optional `initialForce` prop),
    reports `reportPerf("diff_open", ms to loaded)`, closes it 30 s after it loaded, then
    `reportPerf("diff_closed", 0)`.
  - `measure-memory.mjs gitlane … --peak-diff <sha>:<path>`: sets `GITLANE_PERF_DIFF`, takes
    sample **A** 20 s after the `diff_open` line and sample **B** 60 s after the `diff_closed`
    line; prints both TOTAL tables and the PEAK TOTAL (upper bound).

- [ ] **Step 1: Write failing tests:** `App.test.tsx` `perf_diff_target_opens_and_closes`
  (fake timers: target set → DiffView rendered with the file and `initialForce` after first
  paint + 5 s; removed 30 s after load; `reportPerf` called with `diff_open` and `diff_closed`);
  the script's argument parsing in `scripts/lib/footprint.test.mjs` style.
- [ ] **Step 2: Run** `pnpm test` — FAIL; implement; `pnpm test && pnpm build` — PASS.
- [ ] **Step 3: Pick the diff** (read-only): `git -C ~/code/team-repo log --format=%H -n 30 --numstat
  -- package-lock.json` → the commit with the largest change to `package-lock.json`.
- [ ] **Step 4: Measure** with a release build (`pnpm tauri build`; if the DMG step fails as in
  Phase 1, use `target/release/gitlane`): idle, settle 60 s, three runs each on `~/code/team-repo` and
  `~/code/.gitlane-fixtures/synthetic-100k`; peak, three runs on team-repo with `--peak-diff
  <sha>:package-lock.json`. Record per-process rows, TOTAL, PEAK TOTAL, `first_paint` and
  `diff_open` under "Phase 2" in `docs/measurements.md` with date and git sha.
- [ ] **Step 5: Check targets:** idle TOTAL ≤ 300 MB every run; sample A ≤ 450 MB; sample B ≤ 300
  MB (back under idle within a minute of closing). If GitKraken is running with only team-repo open,
  record `node scripts/measure-memory.mjs gitkraken` and check ≤ one third; else note it pending.
  If a target is missed, stop and report the numbers (do not tune silently).
- [ ] **Step 6: Write the owner checklist** into `docs/measurements.md` under "Phase 2 — owner
  checks (real app)": on a throwaway team-repo clone with a local bare remote — edit in an editor →
  WIP updates; stage a hunk and two lines and compare with `git diff --cached`; commit with a
  slow `pre-commit` hook while scrolling the graph; amend; push a new branch (upstream set);
  pull in each mode; force-push after amend; auto-fetch indicator; checkout / create / rename /
  delete branches; remote double-click; stash save/pop with untracked files; tags; each commit-menu
  item; reset hard + restore; a terminal rebase conflict → banner → Continue after resolving in an
  editor; a passphrase-protected key without agent shows the terminal hint. Plus the Phase 1
  checks still pending from `.superpowers/sdd/phase-2-carry-forward.md`.
- [ ] **Step 7: Commit** `chore: Phase 2 measurements and owner checklist`.

---

## Phase 2 done when

- `cargo test --workspace` and `pnpm test` pass; `pnpm build` succeeds.
- On a throwaway clone of team-repo with a local bare remote, the owner's daily flow — edit, stage
  files / hunks / lines, discard, commit and amend with hooks, fetch / pull / push / force-push,
  branch / stash / tag actions, commit-menu items, banner continue/abort, restore previous
  HEAD — works without GitKraken, with git's own errors on failure.
- Idle and peak memory targets are met and recorded in `docs/measurements.md`.

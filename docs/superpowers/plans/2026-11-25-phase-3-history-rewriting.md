# Phase 3 — History Rewriting Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Gitlane replaces GitKraken for the owner's *agent-commit tidy-up*: an interactive
rebase editor (pick / reword / squash / fixup / drop, drag to reorder), the single-commit
edits (edit message, drop, move up / down), rebase the current branch onto a commit, and
drag a branch onto another to merge or rebase — all with the merge-in-range rule,
dirty-tree handling and "Restore previous state" afterwards.

**Architecture:** Every rewrite runs `git rebase -i` with the app writing the **whole todo
file**: `GIT_SEQUENCE_EDITOR` and `GIT_EDITOR` point at the app's own binary started in a
helper mode (`--gitlane-editor`), which copies a prepared todo and fills reword/squash
messages from files keyed by commit sha. The core prepares everything in a marker
directory `<git dir>/gitlane-rebase/` (todo, messages, the HEAD it started from), so a
rebase that stops on a conflict keeps its messages when it is continued from the banner,
and finishing it still yields a restore point. Which rewrites a commit allows is computed
by one core query (`rewrite_info`) when its menu opens; the editor's list comes from
another (`rebase_plan`). New writes are four `Op` variants run through the existing
`run_op` / `Sessions::write_op` path.

**Tech Stack:** Rust (Homebrew rustup), git CLI via `GitRunner`; Tauri 2; React 18 +
TypeScript + Vite; Vitest + Testing Library. No new dependencies.

**Spec:** `docs/superpowers/specs/2026-11-24-git-gui-design.md` (Goal 2 commit menu; "How
it's built" — interactive rebase paragraph; "Calls made after builder review" — history
rewrites and merge commits; Phase 3). Format model and conventions:
`docs/superpowers/plans/2026-11-25-phase-2-everyday-changes.md`.

## Builder calls (owner may override)

1. **"Interactive rebase of the N children of a commit"** rebases the first-parent commits
   *after* that commit (it is the base, not included). Edit message / drop / move act on the
   commit itself; *Move down* swaps it with its parent, *Move up* with its child.
2. **Native menus have no tooltips.** A disabled rewrite item is followed by one disabled,
   explanatory line (`⚠ <reason>`), shown once per reason.
3. **Detached HEAD:** no rewrite and no rebase-onto is offered (the spec scopes rewrites to
   "the checked-out branch").
4. **Rebase onto** follows the merge rule too: if `<onto>..HEAD` contains any merge commit
   (which plain `git rebase` would flatten), it is refused with the merge reason.
5. **Dirty tree:** tracked changes (staged or unstaged; untracked files never count) make the
   UI ask "Stash them during the rebase and re-apply them after?"; yes runs with
   `--autostash`, no cancels. The core refuses a dirty tree without `autostash`.
6. **`rebase.updateRefs`:** when it is true, the core adds the `update-ref` lines git would
   (local branches, not checked out in any worktree, pointing at a rewritten commit), placed
   after the squash/fixup group containing that commit. Branches that moved are listed in
   the result message. Restore covers the current branch only.
7. **Messages** are written by the helper exactly as given; git's normal message cleanup
   then applies (as when editing in a terminal: lines starting with `#` are dropped).
8. **Editor list order** is the graph's: newest at top. *Squash* / *Fixup* combine a row into
   the row **below** it (its older neighbour). A group with a squash gets one "combined
   message" box, prefilled with the group's messages (fixup messages left out).
9. **Drag branch onto branch** (side panel, local and remote rows): dropping onto the checked-
   out branch offers *Merge `<source>` into `<current>`*; dragging the checked-out branch
   offers *Rebase `<current>` onto `<target>`*; otherwise one disabled line says to check one
   of them out. Merge is plain `git merge --no-edit <name>` (repo config decides ff).
10. **Memory measurement** is not repeated in Phase 3 (owner skipped it in Phase 2; the
    intermittent idle-memory issue stays on the backlog).

## Global Constraints

- macOS on Apple Silicon only. Names: product `Gitlane`, app crate `gitlane` (lib
  `gitlane_lib`), core crate `gitlane-core` (lib `gitlane_core`). One window, one web view.
- `cargo` needs `export PATH="/opt/homebrew/opt/rustup/bin:$PATH"` in every shell. Core
  integration tests need the `testutil` feature: run `cargo test --workspace` or
  `cargo test -p gitlane-core --features testutil` (plain `-p gitlane-core` skips them).
- Every `git` call goes through `GitRunner` (prompts off, own session via `setsid`,
  `Access::Write` sets `GIT_EDITOR=true` and `GIT_MERGE_AUTOEDIT=no` unless `RunOptions.env`
  overrides them). Reads use `Access::Read`. Every user-supplied sha goes through
  `diff::check_sha`; every ref name is refused if it starts with `-`.
- Spec, verbatim: interactive rebase and single-commit edits "run `git rebase -i` with the
  app writing the **whole todo file** via `GIT_SEQUENCE_EDITOR`; reword/squash messages are
  supplied via `GIT_EDITOR` pointing to a helper (the app's own binary in a helper mode).
  Before starting: block or auto-stash if the working tree is dirty, and detect an operation
  already in progress. The user's `rebase.updateRefs` setting is respected (it may move other
  branches; show that in the result)."
- Spec, verbatim: rewrites "are offered only for commits on the first-parent path of the
  checked-out branch. If the range to rewrite contains a merge commit, those items are
  disabled with a tooltip saying why — never silently flatten merges. ("Children" of a commit
  = the first-parent path from it to HEAD.)"
- Spec: drop commit confirms first ("Destructive actions … drop commit … ask for
  confirmation"). Failures show git's error verbatim.
- Exact reason strings (core produces them; UI shows them as given):
  `DETACHED` = `HEAD is detached. Check out a branch to rewrite its history.`;
  `NOT_ON_PATH` = `This commit is not on the first-parent history of {branch}.`;
  `MERGE_IN_RANGE` = `The range includes a merge commit. Gitlane never flattens merges.`;
  `NO_CHILDREN` = `No commits after this one.`; `OLDEST` = `This is the oldest commit.`;
  `NEWEST` = `This is the newest commit.`;
  `DIRTY` = `You have uncommitted changes. Commit or stash them first, or let Gitlane stash them during the rebase.`;
  `HEAD_MOVED` = `HEAD has moved since the rebase was planned; nothing was changed.`;
  `MISMATCH` = `The rebase list doesn't match the branch any more; nothing was changed.`;
  `IN_PROGRESS` = `Finish or abort the {operation} in progress first.`
- Every write runs inside `Sessions::write_op` via `run_op` (rewrites are `OpClass::Local`,
  cancellable, streamed). A rewrite returns a `RestorePoint` with `ResetMode::Keep`.
- **Never write to `~/code/team-repo`.** Writes are tested only on throwaway `TestRepo`s (bare
  `TestRepo` as remote). Manual checks use a throwaway clone.
- UI: dark theme; no new UI libraries; menus via `src/menu.ts`, confirmations via
  `confirmAction`, the rebase editor is our own modal like `InputDialog`. DOM tests start
  with `// @vitest-environment jsdom` and mock `./api`, `@tauri-apps/api/event`, `./menu` as
  `src/App.test.tsx` does.

## Review Focus

1. **Paths with spaces or quotes** — the app installed as `/Applications/Gitlane.app/…` and a
   repo under `My Repos/it's here` — the helper still runs and messages land (Task 1
   `editor_command_quotes_paths`, Task 3 `reword_in_repo_path_with_quote_and_space`).
2. **A second Gitlane instance must never see the helper call** — helper mode returns before
   Tauri (and its single-instance plugin, which would forward the argv to the running window)
   starts (Task 1 step "dispatch first in main", `cli_path_ignores_helper_argv`).
3. **The branch changes between opening the editor and pressing Start** (a terminal commit, a
   coding agent) — nothing is rewritten, the user sees `HEAD_MOVED` (Task 3
   `stale_plan_is_refused`).
4. **A conflict mid-rebase** — continuing from the banner still applies the later rewords and
   squash messages, and finishing yields "Restore previous state"; Abort cleans up (Task 3
   `conflict_then_continue_keeps_messages_and_restores`, `abort_removes_marker`).
5. **User config that changes rebase** — `rebase.updateRefs=true`, `rebase.autoSquash=true`,
   `rebase.autoStash=true`, `rebase.missingCommitsCheck=error`, `core.commentChar=;` — the
   result is exactly the todo the user built (Task 3 `hostile_rebase_config`, `update_refs_moves_and_reports`).

---

## File Structure

| File | Responsibility |
|---|---|
| `crates/gitlane-core/src/editor.rs` (new) | Helper mode: `helper_main`, todo copy, keyed message fill; `editor_command` shell quoting |
| `crates/gitlane-core/src/bin/gitlane-editor.rs` (new) | Test-only entry to the helper (`helper_main`) |
| `crates/gitlane-core/src/runner.rs` | `GitRunner::with_editor_helper` / `editor_helper` |
| `crates/gitlane-core/src/rebase.rs` (new) | `rewrite_info`, `rebase_plan`, `build_todo`, `edit_items`, update-ref targets, marker, `run_rebase`, `edit_commit`, `rebase_onto`, `merge` |
| `crates/gitlane-core/src/history.rs` | `step_operation` returns `OpResult` (marker-aware); `write_streamed` keeps stdout and stderr |
| `crates/gitlane-core/src/ops.rs` | `Op::Rebase`, `Op::EditCommit`, `Op::RebaseOnto`, `Op::Merge` |
| `crates/gitlane-core/src/remote.rs` | force-if-includes refusal hint |
| `crates/gitlane-core/tests/rebase.rs` (new) | End-to-end rewrites through the real helper binary |
| `src-tauri/src/main.rs`, `commands.rs`, `lib.rs`, `state.rs` | helper dispatch, `RUNNER` with helper, `rewrite_info` / `rebase_plan` commands |
| `src/types.ts`, `src/api.ts` | new types, ops, commands |
| `src/rebase/todo.ts`, `RebaseEditor.tsx`, `rebase.css` (new) | editor rows model and modal |
| `src/rebase/flows.ts` (new) | autostash ask + the rewrite flows used by menus |
| `src/graph/commitMenu.ts`, `GraphPane.tsx`, `src/App.tsx` | rewrite items, async row menu, editor host |
| `src/sidebar/SidePanel.tsx`, `src/sidebar/dropMenu.ts` (new) | drag branch onto branch |
| `docs/measurements.md` | Phase 3 owner checklist |

---

### Task 1: Editor helper mode

**Files:**
- Create: `crates/gitlane-core/src/editor.rs`, `crates/gitlane-core/src/bin/gitlane-editor.rs`
- Modify: `crates/gitlane-core/src/lib.rs`, `crates/gitlane-core/src/runner.rs`,
  `src-tauri/src/main.rs`, `src-tauri/src/state.rs` (test only), `src-tauri/src/commands.rs` (`RUNNER`)

**Interfaces:**
- Produces:
  - `pub const HELPER_FLAG: &str = "--gitlane-editor";`
  - `pub fn helper_main(args: &[std::ffi::OsString]) -> Option<i32>` — `None` unless
    `args[1] == HELPER_FLAG`. Modes (git appends the file it wants edited as the last arg):
    - `<exe> --gitlane-editor sequence <prepared todo> <git todo file>` → copy prepared over
      git's file, exit 0.
    - `<exe> --gitlane-editor message <marker dir> <git message file>` → read
      `<marker dir>/../rebase-merge/done`, take its last line that is non-empty and not a
      comment (`#`), its second whitespace-separated token is the current commit (maybe
      abbreviated); exactly one file in `<marker dir>/msg/` whose name starts with that token
      → write its bytes over the message file, exit 0; no match → leave the file unchanged,
      exit 0; two matches, or any I/O error → message on stderr, exit 1.
    - Anything else → usage on stderr, exit 2.
  - `pub fn editor_command(helper: &Path, mode: &str, arg: &Path) -> String` — a shell
    command string: each part single-quoted, `'` written as `'\''`.
  - `GitRunner::with_editor_helper(self, path: Option<PathBuf>) -> Self` and
    `GitRunner::editor_helper(&self) -> Option<&Path>`.

- [ ] **Step 1: Write the failing tests** in `editor.rs`:
  `helper_main_ignores_normal_args` (`["gitlane"]`, `["gitlane", "/some/repo"]` → `None`);
  `sequence_mode_copies_todo`; `message_mode_fills_by_done_line` (done =
  `"pick 1111111\n# c\nreword 2222222abc subject\n\n"`, `msg/2222222abcdef…` holds `"new\n"` → file
  becomes `"new\n"`, exit 0); `message_mode_without_key_leaves_file` (exit 0, unchanged);
  `message_mode_ambiguous_prefix_fails` (two keys sharing the prefix → exit 1, unchanged);
  `editor_command_quotes_paths` (`/A B/it's/gitlane` → `'/A B/it'\''s/gitlane' 'message' …`, and
  running it through `sh -c "<cmd> \"$@\"" sh <file>` with a test script proves the args arrive intact).
- [ ] **Step 2: Run** `cargo test -p gitlane-core editor` — expect FAIL (no module).
- [ ] **Step 3: Implement** `editor.rs` and the runner field (default `None`; `Clone`
  carries it). `bin/gitlane-editor.rs`: `std::process::exit(helper_main(&args).unwrap_or(2))`.
- [ ] **Step 4: Dispatch first in main.** `src-tauri/src/main.rs` calls
  `gitlane_core::editor::helper_main` on `std::env::args_os()` and exits with its code
  **before** `gitlane_lib::run()`. `RUNNER` becomes
  `GitRunner::new(git, env).with_editor_helper(std::env::current_exe().ok())`. Add
  `cli_path_ignores_helper_argv` in `state.rs` tests
  (`["gitlane", "--gitlane-editor", "message", "/x", "/y"]` → `None`).
- [ ] **Step 5: Run** `cargo test --workspace` — expect PASS; then `cargo build -p gitlane`
  and `target/debug/gitlane --gitlane-editor sequence <a> <b>` copies `a` to `b` with no window.
- [ ] **Step 6: Commit** `feat(core): editor helper mode for rebase todo and messages`.

---

### Task 2: Rewrite queries and the todo builder

**Files:**
- Create: `crates/gitlane-core/src/rebase.rs` (add `pub mod rebase;` to `lib.rs`)

**Interfaces:**
- Consumes: `ops::{head_ref, head_sha}`, `diff::check_sha`.
- Produces (all `Serialize`; request types also `Deserialize`):
  ```rust
  pub enum RebaseAction { Pick, Reword, Squash, Fixup, Drop }
  pub struct TodoItem { pub sha: String, pub action: RebaseAction, pub message: Option<String> }
  pub struct PlanCommit { pub sha: String, pub summary: String, pub message: String, pub author: String, pub time: i64 }
  /// Oldest first. `base`: the commit the list starts after; None = from the root commit.
  pub struct RebasePlan { pub base: Option<String>, pub head: String, pub branch: String, pub commits: Vec<PlanCommit> }
  pub struct RewriteInfo {
      pub branch: Option<String>, pub is_head: bool, pub children: u32,
      pub edit_blocked: Option<String>, pub move_down_blocked: Option<String>,
      pub children_blocked: Option<String>, pub onto_blocked: Option<String>,
  }
  #[serde(tag = "type")] pub enum CommitEdit { Reword { message: String }, Drop, MoveUp, MoveDown }
  pub struct Todo { pub text: String, pub messages: Vec<(String, String)> } // (full sha, message)
  pub fn rewrite_info(runner: &GitRunner, root: &Path, sha: &str) -> Result<RewriteInfo, GitError>
  pub fn rebase_plan(runner: &GitRunner, root: &Path, base: Option<&str>) -> Result<RebasePlan, GitError>
  pub fn build_todo(commits: &[PlanCommit], items: &[TodoItem], update_refs: &[(String, String)]) -> Result<Todo, GitError>
  pub fn edit_items(commits: &[PlanCommit], sha: &str, edit: &CommitEdit) -> Result<Vec<TodoItem>, GitError>
  pub(crate) fn update_ref_targets(runner: &GitRunner, root: &Path, commits: &[PlanCommit]) -> Result<Vec<(String, String)>, GitError>
  ```
  Reason strings and validation strings are `pub const`s named as in Global Constraints.

`rewrite_info`: one `rev-list --first-parent --parents HEAD --not <sha>^@` (root commit:
`HEAD` alone) — the commit is on the path iff the last listed commit is `sha`; `is_head`
iff the first is; `children` = count − 1; `edit_blocked` = `MERGE_IN_RANGE` if any listed
commit has ≥ 2 parents; `children_blocked` likewise over all but the last, else `NO_CHILDREN`
when 0; `move_down_blocked` = `OLDEST` for a root commit, `MERGE_IN_RANGE` when its parent is a
merge, else `edit_blocked`; `onto_blocked` = `MERGE_IN_RANGE` when
`rev-list --min-parents=2 --count <sha>..HEAD` > 0. Detached → every `*_blocked` is
`DETACHED`; off the path → edit/move/children are `NOT_ON_PATH`.

`rebase_plan`: `log --first-parent --reverse` over `HEAD ^<base>` (or `HEAD`), one record per
commit (`%H %P %an %at %B`, NUL-separated fields, a record separator after `%B`, with
`-c log.showSignature=false`); errors `DETACHED`, `NO_CHILDREN` (empty), `NOT_ON_PATH` (oldest
commit's first parent ≠ base, or with base None not a root commit), `MERGE_IN_RANGE`.

`build_todo` rules (drops are written as `drop <sha>` lines in place but are ignored when
grouping): a *group* is a Pick/Reword followed by its Squash/Fixup items. Errors: item shas ≠
plan shas as a set, or a sha twice → `MISMATCH`; first kept item is Squash/Fixup →
`FIRST_SQUASH` = `The oldest kept commit can't be squashed or fixed up: there is no commit before it to combine with.`;
a message on a Squash/Fixup/Drop → `MSG_ON_SQUASH` = `Only the first commit of a squash or fixup group carries the message.`;
a message that is empty after trim → `EMPTY_MSG` = `A commit message can't be empty.`;
Reword without message → `REWORD_MSG` = `Reword needs a commit message.`;
a group with a Squash whose head has no message → `SQUASH_MSG` = `A squash needs the combined commit message.`
Output: a group with a Squash → head written `pick`, its message keyed to the group's **last**
sha; otherwise a head with a message → `reword`, keyed to the head sha; else `pick`. Lines are
`<cmd> <full sha>\n`. Each `update_refs` entry `(refname, sha)` becomes
`update-ref <refname>\n`, written just before the next group head (or at the end) after the item
with that sha; several at once sorted by refname.

`update_ref_targets`: empty unless `git config --type=bool --get rebase.updateRefs` is `true`;
otherwise `for-each-ref --format=%(refname)%00%(objectname)%00%(worktreepath) refs/heads`,
keeping refs with an empty worktree path whose sha is one of `commits`.

`edit_items`: all `Pick`; `Reword` → that item Reword with the message; `Drop` → Drop;
`MoveUp` / `MoveDown` swap with the newer / older neighbour (`NEWEST` / `OLDEST` when there is
none); sha not in commits → `MISMATCH`.

- [ ] **Step 1: Write the failing tests** (unit tests in `rebase.rs`, `TestRepo` repos):
  `info_linear_branch` (A–B–C–D on main: info(B) = on path, children 2, nothing blocked;
  info(D).is_head; info(A).move_down_blocked == OLDEST);
  `info_merge_in_range` (main: A–M(merge of side S)–C: info(A).edit_blocked ==
  MERGE_IN_RANGE, info(C) clean with children 0 → children_blocked NO_CHILDREN, info(S)
  edit_blocked == NOT_ON_PATH formatted with `main`, info(C).move_down_blocked == MERGE_IN_RANGE);
  `info_detached` (all blocked `DETACHED`);
  `plan_lists_children_oldest_first` (plan(Some(A)) = B, C, D with full messages, head = D);
  `plan_from_root` (plan(None) starts at A); `plan_refuses_merge_and_off_path`;
  `todo_groups_and_messages` (A..D, items `[Pick A Some("ab"), Squash B, Fixup C, Reword D Some("d2")]`
  → text `"pick A\nsquash B\nfixup C\nreword D\n"`, messages `[(C,"ab"),(D,"d2")]`);
  `todo_update_refs_after_group` (ref at B → `…fixup C\nupdate-ref refs/heads/f\nreword D\n"`);
  `todo_drop_then_update_ref` (`[Pick A, Drop B, Pick C]`, ref at B → `"pick A\ndrop B\nupdate-ref refs/heads/f\npick C\n"`);
  `todo_validation_errors` (one assertion per error string above);
  `edit_items_each_edit`; `update_ref_targets_respects_config_and_worktrees` (off → empty; on →
  branch at B listed, a branch at C checked out in a linked worktree not listed).
- [ ] **Step 2: Run** `cargo test -p gitlane-core rebase` — expect FAIL.
- [ ] **Step 3: Implement** `rebase.rs` as specified.
- [ ] **Step 4: Run** `cargo test -p gitlane-core` — expect PASS; `cargo clippy --workspace --all-targets -- -D warnings` clean.
- [ ] **Step 5: Commit** `feat(core): rewrite info, rebase plan and todo builder`.

---

### Task 3: Running rewrites (interactive rebase and single-commit edits)

**Files:**
- Modify: `crates/gitlane-core/src/rebase.rs`, `crates/gitlane-core/src/history.rs`,
  `crates/gitlane-core/src/ops.rs`, `crates/gitlane-core/Cargo.toml`
- Create: `crates/gitlane-core/tests/rebase.rs` (`[[test]] name = "rebase"`, `required-features = ["testutil"]`)

**Interfaces:**
- Consumes: Task 1 `editor_command`, `GitRunner::editor_helper`; Task 2 everything.
- Produces:
  ```rust
  pub struct RebaseRequest { pub base: Option<String>, pub head: String, pub todo: Vec<TodoItem>, pub autostash: bool }
  pub fn run_rebase(runner, root, req: &RebaseRequest, cancel: &CancelToken, on_line: &mut dyn FnMut(StreamLine)) -> Result<OpResult, GitError>
  pub fn edit_commit(runner, root, sha: &str, edit: &CommitEdit, autostash: bool, cancel, on_line) -> Result<OpResult, GitError>
  pub(crate) struct Marker { orig_head: String, branch: String, label: String }  // + write/read/remove/valid
  pub(crate) fn moved_branches(before: &[(String, String)], after: &[(String, String)], current: &str) -> Vec<String>
  // ops.rs
  Op::Rebase { base: Option<String>, head: String, todo: Vec<TodoItem>, autostash: bool }
  Op::EditCommit { sha: String, edit: CommitEdit, autostash: bool }
  // history.rs
  pub fn step_operation(...) -> Result<OpResult, GitError>   // was Result<(), GitError>
  ```
  JSON: `{"kind":"Rebase","base":null,"head":"…","todo":[{"sha":"…","action":"Squash","message":null}],"autostash":false}`,
  `{"kind":"EditCommit","sha":"…","edit":{"type":"Reword","message":"m"},"autostash":true}`.

`run_rebase` checks, in this order, changing nothing on failure: `DETACHED`; operation in
progress → `IN_PROGRESS` (operation name as in `history::command`); HEAD ≠ `req.head` →
`HEAD_MOVED`; `rebase_plan(base)` (its errors); `build_todo` with `update_ref_targets`;
tracked changes (`status --porcelain=v2 --untracked-files=no` non-empty) without `autostash`
→ `DIRTY`; no editor helper → `The message helper is unavailable; nothing was changed.`
Then: recreate `<git dir>/gitlane-rebase/` with `orig-head`, `branch` (full ref), `label`,
`todo`, `msg/<sha>`; snapshot `refs/heads`; run streamed, cancellable
`git rebase -i [--autostash] <base>|--root` with `RunOptions.env` setting
`GIT_SEQUENCE_EDITOR = editor_command(helper, "sequence", <marker>/todo)` and
`GIT_EDITOR = editor_command(helper, "message", <marker>)`. Finished (no operation in
progress) → remove the marker; result message `Rebased {branch}.` (labels below for edits)
plus ` Also moved {a, b} (rebase.updateRefs).` when `moved_branches` is non-empty; restore
point `{label, before: orig, after: new HEAD, branch, mode: Keep}` unless HEAD is unchanged.
Stopped (conflict, empty commit, cancel) → keep the marker, return git's error. Failed with
no rebase in progress → remove the marker, return git's error.

`edit_commit`: base = first parent of `sha` (None for a root commit); `MoveDown` uses the
parent's parent (`OLDEST` for a root commit); `rebase_plan(base)` →
`edit_items` → `run_rebase` with head = plan.head. Labels / messages: `edit message` /
`Edited message of {sha7}.`, `drop commit` / `Dropped {sha7}.`, `move commit` /
`Moved {sha7} up.` / `Moved {sha7} down.`; interactive rebase: `interactive rebase` /
`Rebased {branch}.`

`step_operation` for a rebase: if the marker exists and its `orig-head` equals
`<git dir>/rebase-merge/orig-head`, Continue/Skip run with the same `GIT_EDITOR` (helper
message mode) — otherwise the marker is stale: remove it. When Continue/Skip finish the
rebase, return the marker's restore point (and its message) and remove the marker; Abort
removes it after git succeeds. `write_streamed` reports stderr **and** stdout (stdout lines
appended after stderr, both trimmed, joined by a newline) so conflict lists printed on stdout
are not lost.

- [ ] **Step 1: Write the failing tests** in `tests/rebase.rs` (runner built like
  `ops.rs` tests, `.with_editor_helper(Some(env!("CARGO_BIN_EXE_gitlane-editor").into()))`,
  ops via `run_op`):
  `squash_reword_drop_reorder` (A..E: reorder D above C, squash B into A with message "AB",
  reword E "E2", drop C → `log --format=%s` = `E2, D, AB`, trees correct, restore point
  `before` = old E, label `interactive rebase`, branch `refs/heads/main`);
  `edit_commit_each` (reword middle commit; drop; move up; move down — check subjects order
  and that `Restore` returns to the old HEAD);
  `reword_in_repo_path_with_quote_and_space` (`TestRepo::new_in("my repo's")`);
  `stale_plan_is_refused` (commit after planning → `HEAD_MOVED`, HEAD unchanged);
  `dirty_tree_refused_or_autostashed` (modified tracked file: no autostash → `DIRTY`;
  autostash → rewritten and the modification is still there; untracked-only → allowed);
  `in_progress_refused` (cherry-pick conflict in progress → `IN_PROGRESS` with `cherry-pick`);
  `conflict_then_continue_keeps_messages_and_restores` (reorder so the first pick conflicts,
  later reword "R2": `run_op(Rebase)` errs and a rebase is in progress; resolve in the test,
  `git add`, `run_op(Continue)` → finished, subject "R2" present, result has a restore point
  with label `interactive rebase`, marker gone);
  `abort_removes_marker`; `stale_marker_ignored` (marker with another orig-head + a terminal
  rebase stopped on a reword: Continue uses `GIT_EDITOR=true`, keeps git's message, removes marker);
  `update_refs_moves_and_reports` (`rebase.updateRefs=true`, branch `f` at B: drop A → `f`
  points at the rewritten B, message ends ` Also moved f (rebase.updateRefs).`);
  `hostile_rebase_config` (`rebase.autoSquash=true` with a `fixup! ` commit,
  `rebase.autoStash=true`, `rebase.missingCommitsCheck=error`, `core.commentChar=;`,
  `sequence.editor=false`, `core.editor=false` → the rewrite matches the given todo exactly);
  `step_errors_keep_stdout_and_stderr` (in `history.rs` unit tests: a conflicting cherry-pick
  continued without resolving → error text contains both git's stderr line and the stdout line).
- [ ] **Step 2: Run** `cargo test -p gitlane-core --features testutil` — expect FAIL.
- [ ] **Step 3: Implement** as specified; `Op::Rebase` / `Op::EditCommit` are `OpClass::Local`
  and dispatch to `run_rebase` / `edit_commit`; `Op::Continue` / `Op::Skip` / `Op::Abort` return
  `step_operation`'s `OpResult`. Extend `op_json_shape` with both new ops.
- [ ] **Step 4: Run** `cargo test --workspace` and clippy — expect PASS.
- [ ] **Step 5: Commit** `feat(core): run interactive rebase and single-commit edits`.

---

### Task 4: Rebase onto, merge, force-push hint

**Files:**
- Modify: `crates/gitlane-core/src/rebase.rs`, `crates/gitlane-core/src/ops.rs`,
  `crates/gitlane-core/src/remote.rs`, `crates/gitlane-core/tests/rebase.rs`

**Interfaces:**
- Consumes: Task 3 `Marker`, `moved_branches`, `IN_PROGRESS`/`DIRTY` checks (factor a shared
  `fn preflight(runner, root, autostash) -> Result<(String /*branch ref*/, String /*head*/), GitError>`).
- Produces:
  ```rust
  pub fn rebase_onto(runner, root, onto: &str, autostash: bool, cancel, on_line) -> Result<OpResult, GitError>
  pub fn merge(runner, root, name: &str, cancel, on_line) -> Result<OpResult, GitError>
  Op::RebaseOnto { onto: String, autostash: bool }   // onto: a sha or a local/remote branch name
  Op::Merge { name: String }                          // a local or remote-tracking branch name
  pub const FORCE_IF_INCLUDES_HINT: &str = "The remote branch has commits your local branch never included, so the force push was refused. Look at them in the graph; pull or rebase onto it to include them, then push again.";
  ```

`rebase_onto`: `preflight`; `onto` must not start with `-` and must resolve
(`rev-parse --verify -q --end-of-options <onto>^{commit}`, else `No commit or branch named {onto}.`);
merges in `<onto sha>..HEAD` → `MERGE_IN_RANGE`; write the marker (label `rebase onto {onto
short}`, no todo/messages); streamed, cancellable `git rebase [--autostash] <onto sha>` (no
`-i`, git writes its own update-refs); same finished / stopped / failed handling as
`run_rebase`; message `Rebased {branch} onto {onto}.` (a 40-hex `onto` shown as sha7) + the
moved-branches suffix.

`merge`: operation in progress → `IN_PROGRESS`; `name` must not start with `-` and must exist
as `refs/heads/<name>` or `refs/remotes/<name>` (else `No branch named {name}.`); streamed,
cancellable `git merge --no-edit <name>` inside `with_restore` (label `merge of {name}`, Keep).
A conflict leaves the merge in progress and returns git's error.

`remote::push` with `force`: when git's error contains `remote ref updated since checkout`,
append `\n\n` + `FORCE_IF_INCLUDES_HINT`.

- [ ] **Step 1: Write the failing tests** (in `tests/rebase.rs` unless noted):
  `rebase_onto_branch_and_sha` (feature off main, main advances: RebaseOnto "main" → feature's
  commits on top of main, restore point label `rebase onto main`; RebaseOnto by sha too);
  `rebase_onto_refuses_merges_and_bad_names` (merge in range → `MERGE_IN_RANGE`; `"-x"` and
  `"nope"` → `No commit or branch named …`; detached → `DETACHED`);
  `rebase_onto_conflict_continue_restores` (conflict → in progress; resolve, Continue → restore point);
  `merge_local_and_remote` (Merge "side" and Merge "origin/side" from a clone; restore undoes it;
  `"--help"` refused); `merge_conflict_leaves_merge_in_progress`;
  `force_push_if_includes_hint` (in `remote.rs` tests: clone A and B of a bare origin; B pushes
  a commit; A fetches, amends its tip, force-pushes → error ends with the hint).
- [ ] **Step 2: Run** `cargo test -p gitlane-core --features testutil` — expect FAIL.
- [ ] **Step 3: Implement** as specified; both ops `OpClass::Local`; extend `op_json_shape`.
- [ ] **Step 4: Run** `cargo test --workspace` and clippy — expect PASS.
- [ ] **Step 5: Commit** `feat(core): rebase onto, merge, force-if-includes hint`.

---

### Task 5: App commands and TypeScript plumbing

**Files:**
- Modify: `src-tauri/src/commands.rs`, `src-tauri/src/lib.rs`, `src/types.ts`, `src/api.ts`

**Interfaces:**
- Produces (Tauri, read-only, `blocking(...)` like `commit_files`):
  `rewrite_info(root: String, sha: String) -> Result<RewriteInfo, String>`,
  `rebase_plan(root: String, base: Option<String>) -> Result<RebasePlan, String>`.
- TS (`types.ts`): `RebaseAction`, `TodoItem`, `PlanCommit`, `RebasePlan`, `RewriteInfo`,
  `CommitEdit` mirroring the Rust JSON exactly (`CommitEdit` = `{ type: "Reword"; message: string } | { type: "Drop" } | { type: "MoveUp" } | { type: "MoveDown" }`);
  `Op` gains `Rebase`, `EditCommit`, `RebaseOnto`, `Merge` with the Rust field names.
- TS (`api.ts`): `rewriteInfo(root, sha): Promise<RewriteInfo>`,
  `rebasePlan(root, base: string | null): Promise<RebasePlan>`.

- [ ] **Step 1: Write the failing test** `commands_serialize_rewrite_types` (Rust, in
  `commands.rs` tests): `serde_json::to_value` of a `RewriteInfo` and `RebasePlan` from a
  `TestRepo` has exactly the keys the TS types declare.
- [ ] **Step 2: Run** `cargo test -p gitlane` — expect FAIL.
- [ ] **Step 3: Implement**; register both commands in `lib.rs`.
- [ ] **Step 4: Run** `cargo test --workspace && pnpm test && pnpm build` — expect PASS.
- [ ] **Step 5: Commit** `feat(app): rewrite_info and rebase_plan commands`.

---

### Task 6: Interactive rebase editor

**Files:**
- Create: `src/rebase/todo.ts`, `src/rebase/todo.test.ts`, `src/rebase/RebaseEditor.tsx`,
  `src/rebase/RebaseEditor.test.tsx`, `src/rebase/rebase.css`

**Interfaces:**
- Consumes: Task 5 types.
- Produces:
  ```ts
  export interface EditorRow { sha: string; summary: string; message: string; action: RebaseAction; edited: string | null }
  export function initialRows(plan: RebasePlan): EditorRow[]            // newest first, all Pick
  export function moveRow(rows: EditorRow[], from: number, to: number): EditorRow[]
  export function groupMessage(rows: EditorRow[], head: number): string  // default combined message
  export function problem(rows: EditorRow[]): string | null            // FIRST_SQUASH / EMPTY_MSG text
  export function toTodo(rows: EditorRow[]): TodoItem[]                 // oldest first, core's message rule
  export type OpenRebaseEditor = (plan: RebasePlan) => Promise<TodoItem[] | null>;
  export function useRebaseEditor(): { openEditor: OpenRebaseEditor; host: JSX.Element | null }
  ```
  `toTodo`: a group head (Pick/Reword, with Squash/Fixup rows *above* it) carries
  `edited ?? (group has a Squash ? groupMessage : action === "Reword" ? message : null)`;
  Squash/Fixup/Drop carry null.

Modal (same overlay/IME-safe conventions as `InputDialog`): title `Interactive rebase of
{branch}`, note `Newest at top. Squash and fixup combine a commit into the one below it.`;
one row per commit: drag handle, action `<select>` (Pick / Reword / Squash into below / Fixup
into below / Drop), sha7, summary; a Reword row shows a message textarea; a group head with a
squash shows `Combined message` textarea; dropped rows are struck through. Reorder by dragging
a row (HTML5 drag events; the dragged index kept in state, not `dataTransfer`) or Alt+↑ / Alt+↓
on a focused row. Footer: `problem(rows)` text, `Cancel`, `Start rebase` (disabled while
`problem` is non-null). Esc cancels.

- [ ] **Step 1: Write the failing tests:** `todo.test.ts` — `initial_rows_newest_first`,
  `move_row`, `to_todo_oldest_first_with_group_messages` (rows top→bottom `D Reword` edited
  `"d2"`, `C Fixup`, `B Squash`, `A Pick` → `[A Pick <A msg + "\n\n" + B msg>, B Squash null,
  C Fixup null, D Reword "d2"]`; C's message is not in the group text),
  `problem_first_squash`, `problem_empty_message`. `RebaseEditor.test.tsx` — renders rows,
  Alt+↑ reorders, drag-and-drop reorders (`fireEvent.dragStart` / `dragOver` / `drop`), choosing
  Squash shows the combined box, Start resolves with `toTodo`, Esc resolves null, Start
  disabled with the problem text when the bottom row is Squash.
- [ ] **Step 2: Run** `pnpm test src/rebase` — expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `pnpm test && pnpm build` — expect PASS.
- [ ] **Step 5: Commit** `feat(ui): interactive rebase editor`.

---

### Task 7: Commit-menu rewrites

**Files:**
- Create: `src/rebase/flows.ts`, `src/rebase/flows.test.ts`
- Modify: `src/graph/commitMenu.ts`, `src/graph/commitMenu.test.ts`, `src/graph/GraphPane.tsx`,
  `src/App.tsx`, `src/App.test.tsx`

**Interfaces:**
- Consumes: Task 5 api/types, Task 6 `OpenRebaseEditor`, `useRebaseEditor`.
- Produces:
  ```ts
  /** null = cancelled; false = clean; true = run with autostash (after the user agreed). */
  export async function askAutostash(status: WorkingStatus | null, confirm: Confirm): Promise<boolean | null>
  export interface RewriteCtx extends CommitMenuCtx { info: RewriteInfo; openEditor: OpenRebaseEditor; details: (sha: string) => Promise<CommitDetails> }
  export function editMessageFlow(row: GraphRow, ctx: RewriteCtx): Promise<void>
  export function dropFlow(row: GraphRow, ctx: RewriteCtx): Promise<void>
  export function moveFlow(row: GraphRow, dir: "MoveUp" | "MoveDown", ctx: RewriteCtx): Promise<void>
  export type Confirm = (message: string, okLabel: string) => Promise<boolean>;
  export function rebaseOntoFlow(onto: string, ctx: Pick<RewriteCtx, "status" | "run" | "confirm" | "toast">): Promise<void>
  export function interactiveFlow(row: GraphRow, ctx: RewriteCtx): Promise<void>
  ```
  `commitMenu(row, ctx: CommitMenuCtx & { info: RewriteInfo | null; openEditor; details })` — `info`
  null (query failed) disables the rewrite items with that error line.
  GraphPane's `rowMenu` prop becomes `(row) => MenuEntry[] | Promise<MenuEntry[]>`; App's
  `rowMenu` awaits `rewriteInfo(root, row.sha)` first.

Ask strings: autostash `You have uncommitted changes. Stash them during the rebase and
re-apply them after?` / `Stash and continue`; drop `Drop {sha7} "{summary}" from {branch}?
You can restore the previous state afterwards.` / `Drop`; interactive Start with drops
`Drop {n} commit(s) from {branch}?` / `Drop and rebase`. Edit message prompt: title
`Edit commit message`, one multiline field prefilled with the full message from
`details(sha)`; unchanged or empty → nothing runs. Ops run with `{ stream: true, label }`
(`Rebase`, `Edit message`, `Drop commit`, `Move commit`, `Rebase onto`), result message
toasted.

Menu, after *Revert commit*: `Rebase {branch} onto this commit` (onto_blocked);
`Interactive rebase of the {N} children…` (`child…` when N = 1; children_blocked); a
separator; `Edit commit message…`, `Drop commit…`, `Move commit up` (`NEWEST` when
`is_head`), `Move commit down` (move_down_blocked); each distinct reason once as a disabled
`⚠ {reason}` line right after the group. All of them also disabled while an operation is in
progress (existing `busy` rule).

- [ ] **Step 1: Write the failing tests:** `flows.test.ts` — `ask_autostash_clean_dirty_cancel`,
  `edit_message_runs_reword_with_prefilled_message`, `edit_message_unchanged_does_nothing`,
  `drop_confirms_then_runs`, `move_sends_direction_and_autostash`,
  `interactive_opens_editor_and_runs_rebase` (plan from `rebasePlan(root, row.sha)`, todo
  passed through, `head` = plan.head), `interactive_with_drops_confirms`.
  `commitMenu.test.ts` — items and labels for a clean info; blocked info shows disabled items +
  one `⚠` line per distinct reason; N = 1 label; detached info; busy disables all rewrites.
  `App.test.tsx` — right-click a row calls `rewriteInfo` and shows the rewrite items.
- [ ] **Step 2: Run** `pnpm test` — expect FAIL.
- [ ] **Step 3: Implement**; App mounts `useRebaseEditor().host` next to the prompt host.
- [ ] **Step 4: Run** `pnpm test && pnpm build` — expect PASS.
- [ ] **Step 5: Commit** `feat(ui): commit-menu history rewrites`.

---

### Task 8: Drag branch onto branch

**Files:**
- Create: `src/sidebar/dropMenu.ts`, `src/sidebar/dropMenu.test.ts`
- Modify: `src/sidebar/SidePanel.tsx`, `src/sidebar/SidePanel.test.tsx`, `src/App.tsx`, `src/App.css`

**Interfaces:**
- Consumes: Task 7 `rebaseOntoFlow`; `RefMenuCtx`.
- Produces:
  ```ts
  export interface DragRef { name: string; local: boolean }   // "feature" or "origin/feature"
  export function dropMenu(source: DragRef, target: DragRef, current: string | null, ctx: RefMenuCtx & { status: WorkingStatus | null }): MenuEntry[]
  ```
  SidePanel prop `onBranchDrop?: (source: DragRef, target: DragRef) => void`; local and remote
  rows are `draggable` and drop targets (a dragover highlight class `sp-drop`); dropping on
  itself does nothing.

`dropMenu`: target is current → `Merge {source} into {current}` (`Op::Merge { name: source.name }`,
stream, label `Merge`); source is current → `Rebase {current} onto {target}` (`rebaseOntoFlow`);
neither → one disabled line `Check out {source} or {target} first.` Busy (operation in
progress) disables the actions.

- [ ] **Step 1: Write the failing tests:** `dropMenu.test.ts` — each of the three cases, the
  ops sent, busy; `SidePanel.test.tsx` — dragging one row onto another calls `onBranchDrop`
  with both refs, onto itself does not.
- [ ] **Step 2: Run** `pnpm test` — expect FAIL.
- [ ] **Step 3: Implement**; App shows `dropMenu(...)` with `showContextMenu`.
- [ ] **Step 4: Run** `pnpm test && pnpm build` — expect PASS.
- [ ] **Step 5: Commit** `feat(ui): drag a branch onto another to merge or rebase`.

---

### Task 9: Tidy-up scenario and owner checklist

**Files:**
- Modify: `crates/gitlane-core/tests/rebase.rs`, `docs/measurements.md`

- [ ] **Step 1: Write** `agent_tidy_up_workflow` (core integration): a bare origin and a clone;
  `feature` off `main` with 6 agent-style commits (`wip`, `fixup! …`, a typo commit, a revert
  of an earlier experiment, …) pushed; main advances on origin. Through `run_op` only: Fetch;
  RebaseOnto `origin/main`; interactive Rebase (squash two, fixup one, reword one, drop the
  experiment and its revert, reorder one); EditCommit MoveUp; Push `force: true` → origin's
  `feature` equals the local result, its history is linear on top of `origin/main`, every step
  returned a restore point, and restoring the last one works.
- [ ] **Step 2: Run** `cargo test --workspace` — expect PASS (the behaviour already exists;
  fix anything this end-to-end run uncovers in the owning module, with a focused test there).
- [ ] **Step 3: Owner checklist.** Add a `## Phase 3 owner checklist` section to
  `docs/measurements.md`: on a throwaway clone of team-repo, in the built app — the tidy-up steps
  above through the UI (menu items, editor drag, Squash/Reword boxes, drop confirm, dirty-tree
  ask, a conflict continued from the banner, Restore, drag-to-merge/rebase), each with an
  unchecked box; note that memory was not re-measured (builder call 10).
- [ ] **Step 4: Run** `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings && pnpm test && pnpm build` — expect PASS.
- [ ] **Step 5: Commit** `test: agent tidy-up workflow end to end; Phase 3 owner checklist`.

---

## Phase 3 done when

- All tasks committed; `cargo test --workspace`, clippy, `pnpm test`, `pnpm build` pass.
- `agent_tidy_up_workflow` passes through `run_op` alone.
- The owner's checklist in `docs/measurements.md` exists for the owner to run (the app's
  screen can't be checked by the builder).
- Backlog still open after Phase 3 (from Phase 2): intermittent high idle memory; one ops
  queue for all tabs; line actions on added/deleted files; cancelled commit leaves no restore
  point; UI polish (buttons while queued, InputDialog focus trap, keyboard reach of Stage,
  "Restored" toast, banner result toasts, pruning restore points); Phase 1–2 owner checklists.

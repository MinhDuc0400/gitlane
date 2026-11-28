# Phase 5 — Switch-over Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Gitlane is ready to replace GitKraken for daily use: keyboard shortcuts for the common actions with a help overlay, the rough edges and backlog items that daily use of Phases 1–4 turned up, the idle-memory issue investigated and fixed or bounded, and final memory and speed measurements recorded. Uninstalling GitKraken is the owner's success test and is not part of the build.

**Architecture:** Shortcuts are one registry of actions (`src/keys/actions.ts`) with one window-level keydown dispatcher (`src/keys/useShortcuts.ts`) that ignores keys while the user is typing, and a help overlay listing the registry. The op queue becomes one queue per repo tab (`src/ops/useOps.ts`), so a fetch in one repo no longer blocks another and each tab has its own output panel. Small UI and core fixes follow the backlog. The memory investigation is time-boxed: measure, find the cause of the intermittent high idle memory, fix it or record why it stays. Final measurements use the existing `scripts/measure-memory.mjs`.

**Tech Stack:** Rust (Homebrew rustup), `gitlane-core`; Tauri 2; React 18 + TypeScript + Vite; Vitest + Testing Library. No new dependencies.

**Spec:** `docs/superpowers/specs/2026-11-24-git-gui-design.md` — Phase 5; "Calls made after builder review" (keyboard, small conveniences); Goal 1 (smooth scrolling); "Performance target" (idle ≤ 300 MB and ≤ one third of GitKraken; peak ≤ 450 MB; first graph paint < 500 ms on the test repo, < 1 s on the 100k synthetic repo). Format model: `docs/superpowers/plans/2026-11-28-phase-4-conflicts.md`.

## Builder calls (owner may override)

1. **Shortcuts are our choice, not a copy of GitKraken's.** We have no reliable list of GitKraken's shortcuts to match. The set below is conventional macOS and is written in the registry, so the owner can change one line. Default set:
   - ⌘F find (exists); ⌘R reload the tab; ⌘⇧F fetch; ⌘⇧L pull (repo default mode); ⌘⇧P push; ⌘B new branch; ⌘⇧S stash save; ⌘W close tab; ⌘/ help overlay; Esc closes the open diff or conflict view (exists in DiffView; added to the conflict view).
   - In the WIP commit box: ⌘⏎ commits (exists as a button; the key is added).
   - Keys are ignored while focus is in an input, a textarea, a select or an editable element, except ⌘-combinations.
2. **Per-repo queue, one output panel per tab.** The spec says "The UI queues ops per repo". The shared queue in Phase 2 is a deferred item. Each tab owns its queue, panel and Cancel. Toolbar buttons are disabled while that tab's queue is busy.
3. **Memory investigation is time-boxed to this phase.** The hypothesis to test first: the graph is opened twice on some launches ("the graph sometimes opens twice", docs/measurements.md). If the hypothesis is wrong, the result is written down with the measurements, and the target stays open as a known issue.
4. **Line actions on added and deleted files are implemented** (the `git add -p` header rewrite), not left disabled. This is the one core feature in this phase.
5. **No new dependencies.** Anything that would need one is deferred and recorded.
6. **GitKraken is measured only with the owner present.** `node scripts/measure-memory.mjs gitkraken` reads GitKraken's processes, and GitKraken belongs to the owner. The final comparison step is written as an owner-run checklist item, not run by Claude.

## Global Constraints

- macOS on Apple Silicon only. Names: product `Gitlane`, app crate `gitlane` (lib `gitlane_lib`), core crate `gitlane-core` (lib `gitlane_core`). One window, one web view.
- `cargo` needs `export PATH="/opt/homebrew/opt/rustup/bin:$PATH"` in every shell. Core integration tests run under `cargo test --workspace`.
- Every `git` call goes through `GitRunner`. Writes go through `run_op` / `Sessions::write_op`.
- **Spec, verbatim (Performance target):** "Idle target: at most one third of GitKraken's figure under the same conditions, and no more than **300 MB**." and "Peak target: with a large diff (`package-lock.json`) or the conflict editor open: no more than **450 MB**, and back under the idle target within a minute of closing it."
- **Spec, verbatim (speed):** "first graph paint under **500 ms** on the test repo and under **1 s** on the synthetic 100k-commit repo, on the owner's Mac."
- **Never write to `~/code/team-repo`.** Measurements read it only. Write operations are tested only on throwaway `TestRepo`s.
- Shortcut rules: keys are ignored while focus is in an input, textarea, select or contenteditable element, except ⌘-combinations; a shortcut never fires for an action that is disabled in the UI.
- Destructive actions still confirm first (the spec list is unchanged).
- Failures show git's error verbatim.
- UI: dark theme; no new UI libraries. DOM tests start with `// @vitest-environment jsdom` and mock `./api`, `@tauri-apps/api/event`, `./menu` as `src/App.test.tsx` does.
- `localStorage` access is wrapped in try/catch.

## Review Focus

1. **Shortcuts firing while typing** — ⌘⇧S, ⌘B or Esc pressed in the commit message box, a find box or a rebase row must not trigger an action or lose the typed text (Task 1 `keys_ignored_in_inputs`, `escape_in_input_is_not_global`).
2. **Two repos busy at once** — a long fetch in tab A must not block a commit in tab B, and tab A's output must not show in tab B (Task 2 `queues_are_per_tab`, `output_panel_is_per_tab`).
3. **Close a tab with an op running** — the op is cancelled or finished, its restore point is not lost for the tab still open, and the queue for the closed tab is released (Task 2 `closing_tab_releases_queue`).
4. **A cancelled commit or cherry-pick that moved HEAD** — the user still gets a restore point (the backlog item), with Cancelled as the message (Task 4 `cancelled_commit_keeps_restore_point`).
5. **Line staging on an added or deleted file** — the staged index equals what `git add -p` would produce for the chosen lines, including a file that is new in the working copy (Task 5 `add_p_line_on_new_file_matches_git`, `line_on_deleted_file_matches_git`).

---

## File Structure

| File | Responsibility |
|---|---|
| `src/keys/actions.ts` (new) | The action registry: id, label, default key, scope, handler name |
| `src/keys/useShortcuts.ts` (new) | One window keydown dispatcher; input-focus rule |
| `src/keys/HelpOverlay.tsx` (new) | The ⌘/ overlay listing the registry |
| `src/ops/useOps.ts`, `src/App.tsx` | One op queue per tab; restore points kept per tab and pruned on close |
| `src/toolbar/Toolbar.tsx` | Buttons disabled while the tab's queue is busy |
| `src/dialogs/InputDialog.tsx`, `src/rebase/RebaseEditor.tsx` | Focus trap |
| `src/wip/WipPanel.tsx` | Stage button reachable by keyboard |
| `crates/gitlane-core/src/patch.rs` | Header rewrite for line staging of added and deleted files |
| `crates/gitlane-core/src/wip.rs`, `crates/gitlane-core/src/ops.rs` | Line actions on added/deleted files; comment-char and cleanup for commit messages |
| `crates/gitlane-core/src/rebase.rs` | Marker validity hardening |
| `crates/gitlane-core/src/ops.rs` (`with_restore`) and `src-tauri/src/commands.rs` | Restore point for a cancelled commit or cherry-pick that moved HEAD |
| `src/App.tsx` | Result toasts ("Restored …", "Already up to date" for no-op results) |
| `docs/measurements.md` | Phase 5 measurements and owner checklist |

---

### Task 1: Shortcut registry, dispatcher and help overlay

**Files:**
- Create: `src/keys/actions.ts`, `src/keys/useShortcuts.ts`, `src/keys/HelpOverlay.tsx`, and tests `src/keys/actions.test.ts`, `src/keys/useShortcuts.test.tsx`, `src/keys/HelpOverlay.test.tsx`
- Modify: `src/App.tsx` (mount `useShortcuts` and `HelpOverlay`; pass handlers), `src/wip/CommitBox.tsx` (⌘⏎ commit key), `src/graph/FindBar.tsx` (keep ⌘F working through the registry; GraphPane's own listener is removed)

**Interfaces:**
- Produces:
  ```ts
  export interface ShortcutAction { id: string; label: string; key: string; /* e.g. "mod+shift+f", "mod+/", "escape" */ }
  export const ACTIONS: ShortcutAction[];           // the default set in builder call 1
  export function matches(e: KeyboardEvent, key: string): boolean;   // mod = ⌘ on macOS, Ctrl elsewhere
  export function isTyping(target: EventTarget | null): boolean;     // input, textarea, select, contenteditable
  export function useShortcuts(handlers: Partial<Record<string, () => void>>, enabled: boolean): void;
  export function HelpOverlay(props: { open: boolean; onClose: () => void }): JSX.Element | null;
  ```
  Handlers are keyed by action id (`find`, `reload`, `fetch`, `pull`, `push`, `newBranch`, `stash`, `closeTab`, `help`, `closeView`, `commit`).

- [ ] **Step 1: Write the failing tests:**
  `keys_ignored_in_inputs` — dispatching ⌘⇧S with `document.activeElement` an `<input>` does not call the `stash` handler; dispatching it on the body does.
  `escape_in_input_is_not_global` — Esc in a textarea does not call `closeView`; Esc on the body does.
  `mod_combinations_fire_in_inputs` — ⌘F fires `find` even while an input is focused.
  `disabled_handler_does_not_fire` — a missing handler for an action does nothing, no error.
  `help_overlay_lists_registry` — every action label and key appears once.
- [ ] **Step 2: Run** `pnpm test src/keys` — expect FAIL.
- [ ] **Step 3: Implement** `actions.ts`, `useShortcuts.ts`, `HelpOverlay.tsx`; mount in `App.tsx`; remove the GraphPane ⌘F listener and route ⌘F through the registry.
- [ ] **Step 4: Run** `pnpm test && pnpm build` — expect PASS.
- [ ] **Step 5: Commit** `feat(ui): shortcut registry, dispatcher and help overlay`.

---

### Task 2: One op queue per tab

**Files:**
- Modify: `src/ops/useOps.ts`, `src/App.tsx`, `src/toolbar/Toolbar.tsx`, `src/ops/OpPanel.tsx`, and their tests (`useOps.test.tsx`, `OpPanel.test.tsx`, `App.test.tsx`, `Toolbar.test.tsx`)

**Interfaces:**
- Produces: `useOps(root: string | null)` keeps its queue, panel state and `cancel` per `root`. A tab switch shows that tab's panel. Closing a tab cancels its running op (if any), drops its queue, and removes its restore point. The toolbar receives `busy: boolean` for the active tab and disables the fetch, pull, push and branch buttons while it is true.

- [ ] **Step 1: Write the failing tests:** `queues_are_per_tab` (tab A runs a slow op; tab B's `run` starts immediately); `output_panel_is_per_tab` (tab A's streamed lines do not appear when tab B is active); `closing_tab_releases_queue` (closing A cancels its op and B's queue is unaffected); `toolbar_disabled_while_busy` (buttons disabled while the active tab is busy, enabled again after).
- [ ] **Step 2: Run** `pnpm test` — expect FAIL.
- [ ] **Step 3: Implement** the per-root queue (a `Map<string, Queue>` keyed by root, inside the hook or a context). Keep the public `RunOp` signature unchanged.
- [ ] **Step 4: Run** `pnpm test && pnpm build` — expect PASS.
- [ ] **Step 5: Commit** `feat(ui): one op queue and output panel per repo tab`.

---

### Task 3: Result copy and toasts

**Files:**
- Modify: `src/App.tsx`, `src/ops/useOps.ts` (`noteText`), `src/banner/OperationBanner.tsx`, `src/banner/OperationBanner.test.tsx`, `src/App.test.tsx`, `src/App.tsx` (restore point pruning on tab close)

**Interfaces:**
- Produces: a successful Restore toasts "Restored {branch} to {sha7}." (already produced by core: make sure the toast shows it, not only the "done" label). A successful op whose core result has no restore point and no message (rebase onto already up to date, merge already up to date, reset to HEAD) toasts "Nothing to do: {what}." using the op label. Banner Continue/Skip/Abort toast their result message the same way the menus do. `restorePoints[root]` is deleted when the tab closes.

- [ ] **Step 1: Write the failing tests:** `restored_toast_says_restored` (a Restore result's message is shown); `noop_merge_toasts_nothing_to_do` (a merge with no restore point and no message toasts "Nothing to do: merge of side."); `banner_result_toasts` (Continue's message is toasted); `close_tab_prunes_restore_point` (after close, the restore point for that root is gone from App state).
- [ ] **Step 2: Run** `pnpm test` — expect FAIL.
- [ ] **Step 3: Implement** as specified.
- [ ] **Step 4: Run** `pnpm test && pnpm build` — expect PASS.
- [ ] **Step 5: Commit** `fix(ui): restored and no-op results toast clearly; prune restore points on close`.

---

### Task 4: Focus traps, keyboard reach, and cancelled commit restore point

**Files:**
- Modify: `src/dialogs/InputDialog.tsx`, `src/rebase/RebaseEditor.tsx`, `src/wip/WipPanel.tsx`, `src/wip/WipFileList.tsx`, and their tests
- Modify: `crates/gitlane-core/src/runner.rs` (`GitError::CancelledAfterMove` variant), `crates/gitlane-core/src/ops.rs` (`with_restore`), `crates/gitlane-core/src/history.rs` (cherry-pick and commit), `src-tauri/src/commands.rs` (map the variant), `src/ops/useOps.ts` (`cancelled: true` plus the restore point)
- Test: `crates/gitlane-core/tests/restore.rs` (new; `[[test]]` with `required-features = ["testutil"]`)

**Interfaces:**
- Produces (core): when an op that moves HEAD (commit, amend, cherry-pick, revert) is cancelled after HEAD moved, the error is `GitError::Cancelled` as now, and the app receives the restore point through a new field on the cancelled outcome. Concretely: `run_op` returns `Err(GitError::CancelledAfterMove { restore: RestorePoint })` in that case, and `Display` is `Cancelled`. The app's `useOps` maps it to `{ ok: false, cancelled: true }` and `trackedRun` stores the restore point before the cancel is reported.
- Produces (UI): InputDialog and RebaseEditor trap Tab/Shift+Tab inside the dialog. The Stage hover button is also reachable by Tab, and Enter on the focused row stages it.

- [ ] **Step 1: Write the failing tests:**
  Core `cancelled_commit_keeps_restore_point` — a commit hook that sleeps, cancelled after HEAD moved; the error is `CancelledAfterMove` with `before` = old HEAD and `after` = new HEAD; `Display` is "Cancelled".
  UI `dialog_tab_is_trapped` — Tab from the last field returns to the first; Shift+Tab from the first goes to the last.
  UI `stage_button_reachable_by_keyboard` — the row is focusable and Enter stages it.
- [ ] **Step 2: Run** `cargo test --workspace` and `pnpm test` — expect FAIL.
- [ ] **Step 3: Implement** as specified.
- [ ] **Step 4: Run** `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings && pnpm test && pnpm build` — expect PASS.
- [ ] **Step 5: Commit** `fix: focus traps, keyboard stage, restore point after a cancelled commit`.

---

### Task 5: Line staging on added and deleted files

**Files:**
- Modify: `crates/gitlane-core/src/patch.rs`, `crates/gitlane-core/src/wip.rs` (`apply_patch_action`), `crates/gitlane-core/src/diff.rs` if the staging diff needs the new-file header
- Modify: `src/diff/DiffView.tsx` (re-enable line selection for added and deleted files, remove the stopgap disable)

**Interfaces:**
- Produces: `apply_patch_action(runner, root, action, path, hunk, lines, hash)` accepts lines in an added or deleted file. The patch header is rewritten as `git add -p` does: for an added file, the new-file header with `--- /dev/null`; for a deleted file, `+++ /dev/null`, and only the selected `-` lines are kept with their context.

- [ ] **Step 1: Write the failing tests** in `crates/gitlane-core/tests/` or `patch.rs` tests, comparing with real git: `add_p_line_on_new_file_matches_git` (a new file, select 2 of 4 lines, the staged blob equals what `git add -p` yields with the same choices scripted through `git apply --cached` of the reference patch); `line_on_deleted_file_matches_git` (delete a file, stage the deletion of selected lines); `hunk_on_new_file_unchanged` (whole-hunk staging still works).
- [ ] **Step 2: Run** `cargo test -p gitlane-core --features testutil patch` — expect FAIL.
- [ ] **Step 3: Implement** the header rewrite in `patch.rs`; the UI change in `DiffView.tsx` removes the stopgap.
- [ ] **Step 4: Run** `cargo test --workspace && pnpm test && pnpm build` — expect PASS.
- [ ] **Step 5: Commit** `feat(core): stage selected lines of added and deleted files`.

---

### Task 6: Core small fixes (commit messages, marker hardening)

**Files:**
- Modify: `crates/gitlane-core/src/wip.rs` (`commit`: honour `core.commentChar` and `commit.cleanup` when checking whether a message is empty; the message text itself is unchanged)
- Modify: `crates/gitlane-core/src/rebase.rs` (`Marker::valid`: also compare the marker's todo with `rebase-merge/git-rebase-todo` when that file exists)

**Interfaces:**
- Produces: no new public names. `Marker::valid(&self, git_dir)` returns false when `rebase-merge/git-rebase-todo` exists and its content differs from the marker's `todo`, in addition to the `orig-head` check.

- [ ] **Step 1: Write the failing tests:** `commit_comment_char_auto_matches_git` (a message `"#123 fix"` with `core.commentChar=auto` is accepted exactly as git accepts it); `stale_marker_with_other_todo_ignored` (a terminal `rebase -i` from the same HEAD with a different todo does not reuse the marker's messages).
- [ ] **Step 2: Run** `cargo test -p gitlane-core --features testutil` — expect FAIL.
- [ ] **Step 3: Implement** as specified.
- [ ] **Step 4: Run** `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings` — expect PASS.
- [ ] **Step 5: Commit** `fix(core): commit message comment char follows git; stale rebase markers ignored`.

---

### Task 7: Idle memory investigation

**Files:**
- Modify: whatever the investigation finds (expected: `src/App.tsx`, `src/graph/GraphPane.tsx` or the graph hook, `src-tauri/src/commands.rs` or `session.rs`)
- Modify: `docs/measurements.md` (the finding, with the measurements)

**Interfaces:** none new. The task is an investigation with a written result.

- [ ] **Step 1: Reproduce and count.** Build the release app. Launch it on a throwaway clone of team-repo (not `~/code/team-repo`), only that repo open, settle 60 s, and record the footprint with `pnpm measure gitlane --binary <path> --repo <clone>`. Repeat 10 launches. Record each total, and for each launch the number of `graph_open` calls, from a temporary counter printed to stderr in a debug build.
- [ ] **Step 2: Test the hypothesis.** The spec note says the graph sometimes opens twice. If the counter shows two `graph_open` calls for one tab, find the second caller (an effect that re-runs, a listener registered twice, or a second tab restore path) and write a failing test for it, then fix it. If the counter shows one call per tab, the hypothesis is rejected; record that.
- [ ] **Step 3: Decide.** If the high idle runs (over 300 MB) remain after any fix, record the WebContent and GPU growth per run and stop. The investigation ends with either a fix (with the before and after numbers) or a written finding that names the cause as not yet found. Either way the target stays visible in the checklist.
- [ ] **Step 4: Run** `pnpm test && pnpm build` — expect PASS. Remove the temporary counter before the commit.
- [ ] **Step 5: Commit** `fix(app): <cause>` if a fix was found, otherwise `docs: idle memory investigation result` with the measurements.

---

### Task 8: Final measurements and owner checklist

**Files:**
- Modify: `docs/measurements.md` (Phase 5 section)

**Interfaces:** none.

- [ ] **Step 1: Idle memory and speed.** On a throwaway clone of team-repo, with only that repo open, settled 60 s: `pnpm measure gitlane --binary <path> --repo <clone> --settle 60` ten times; record the median and the worst. Peak: `pnpm measure gitlane --binary <path> --repo <clone> --peak-diff <sha>:package-lock.json` once. Speed: record the first graph paint on the test repo and on the synthetic 100k repo (`crates/gitlane-core/src/bin/gen-synthetic-repo.rs`), using the perf hook the app already has.
- [ ] **Step 2: Compare against the spec.** Idle ≤ 300 MB; peak ≤ 450 MB; first paint < 500 ms (test repo) and < 1 s (100k repo). Write PASS or FAIL for each with the numbers.
- [ ] **Step 3: Owner checklist.** Add `## Phase 5 owner checklist` to `docs/measurements.md`:
  - [ ] Run `node scripts/measure-memory.mjs gitkraken` with only team-repo open in GitKraken, settled 60 s, and record the figure. Idle target: Gitlane ≤ one third of it and ≤ 300 MB.
  - [ ] Use Gitlane for one normal working day in place of GitKraken: commit, fetch, push, branch, stash, a rebase, a conflict. Record every rough edge.
  - [ ] Try each shortcut in the help overlay (⌘/).
  - [ ] Uninstall GitKraken (success test).
- [ ] **Step 4: Run** `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings && pnpm test && pnpm build` — expect PASS.
- [ ] **Step 5: Commit** `docs: Phase 5 measurements and owner checklist`.

---

### Task 9: Split diff wraps long lines (daily-use fix)

**Why:** in the split view, long lines run off the right edge and need a sideways scroll, unlike GitKraken's split view. The Phase 1 layout sized both columns to the longest line on purpose.

**Files:**
- Modify: `src/diff/DiffView.tsx` (split column sizing, row heights), `src/diff/split.ts` if the row model needs the wrapped height, `src/App.css` or the diff stylesheet (wrapping, `word-break`), and tests `src/diff/DiffView.test.tsx`.

**Interfaces:**
- Produces: in split mode each side takes half the diff width. Long lines soft-wrap inside their half (`white-space: pre-wrap; overflow-wrap: anywhere`). Row heights follow the wrapped line count, so the virtualised list still works (measure the rendered height of visible rows, or estimate from the line length and the column width, and keep the estimate in one function). Unified mode is unchanged.

**Ruling:** wrapping is chosen over horizontal scroll; ellipsis is rejected because it hides code. Cost if wrong: taller rows for long lines, which the owner can see and reject.

- [ ] **Step 1: Write the failing tests:** `split_wraps_long_lines` (a line longer than the column width gets the wrap class, and no horizontal scrollbar is needed: the row's `scrollWidth` is not greater than its `clientWidth` in a jsdom-stubbed layout); `split_row_height_follows_wrapped_lines` (a two-line wrapped row is twice the height of a one-line row in the height function); `unified_unchanged` (unified rows keep their current height).
- [ ] **Step 2: Run** `pnpm test src/diff` — expect FAIL.
- [ ] **Step 3: Implement** as specified. Remove the longest-line column sizing in split mode.
- [ ] **Step 4: Run** `pnpm test && pnpm build` — expect PASS.
- [ ] **Step 5: Commit** `feat(ui): split diff wraps long lines instead of scrolling sideways`.

### Task 10: Collapsible branch folders in the side panel (daily-use fix)

**Why:** GitKraken groups branch names by `/` into collapsible folders (for example `feature/`, `fix/`). Gitlane lists every branch flat. The section headers (Local, Remote, Tags, Stashes, Worktrees) already collapse; the request is about the branch names.

**Files:**
- Modify: `src/sidebar/SidePanel.tsx` (group the Local and Remote rows into a folder tree, with a `▾`/`▸` toggle per folder), `src/sidebar/useSidePanelData.ts` if the grouping belongs there, and tests `src/sidebar/SidePanel.test.tsx`.
- Create: `src/sidebar/branchTree.ts` (pure function `groupBranches(names: string[]): Tree`) and `src/sidebar/branchTree.test.ts`.

**Interfaces:**
- Produces: `groupBranches(names: string[]): BranchNode[]`, where a node is either `{ kind: "folder"; name: string; path: string; children: BranchNode[] }` or `{ kind: "branch"; name: string; full: string }`. Folder state is kept per `path` in `localStorage` (try/catch), key `gitlane.sidebar.folders`. A folder shows its branch count. Solo and Hide buttons stay on branch rows.

**Ruling:** folders group on `/` only. A branch named `feature` and a folder `feature/` cannot coexist in git, so there is no clash. Cost if wrong: an extra level of nesting for some names; the owner can flatten by setting the folder state.

- [ ] **Step 1: Write the failing tests:** `branchTree.test.ts` — `groups_by_slash` (`feature/a`, `feature/b`, `main` gives a `feature` folder with two children and a `main` branch); `nested_folders` (`feature/x/y` gives folder `feature` > folder `x` > branch `y`); `flat_names_stay_flat`. `SidePanel.test.tsx` — `folder_collapses_and_remembers` (clicking a folder hides its branches; the state survives a remount through localStorage); `branch_row_keeps_solo_and_hide`.
- [ ] **Step 2: Run** `pnpm test src/sidebar` — expect FAIL.
- [ ] **Step 3: Implement** as specified.
- [ ] **Step 4: Run** `pnpm test && pnpm build` — expect PASS.
- [ ] **Step 5: Commit** `feat(ui): group side-panel branches into collapsible folders`.

## Phase 5 done when

- Every task is committed; the full gate passes.
- The shortcut help overlay lists the registry, and every shortcut in it works in the built app (owner checklist).
- Measurements are recorded with PASS or FAIL against each spec target; any FAIL has its cause in the checklist.
- The owner has run the checklist and uninstalled GitKraken. This is the success test; Claude does not run it.
- The backlog (`gitlane-backlog` memory) is updated with whatever remains.

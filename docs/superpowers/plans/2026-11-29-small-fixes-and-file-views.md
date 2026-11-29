# Small fixes and file history / blame Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Fix four known small bugs, then add file history and blame so reviewing "who changed this line and why" works without leaving Gitlane.

**Architecture:** Three small UI fixes (rebase message check, per-repo error banners, remote folder keys). Then a new core module `filehist` (two read-only functions over `git log --follow` and `git blame --porcelain`), two Tauri commands, and a centre "file view" in the UI (history list and blame table) opened from the file context menus, living beside the diff and conflict views.

**Tech Stack:** Rust (gitlane-core `filehist.rs`, src-tauri commands), React/TypeScript (`src/fileview/`), Vitest, system `git`.

**Spec:** `docs/superpowers/specs/2026-11-24-git-gui-design.md`. Its non-goal "file history/blame" is lifted by the owner (2026-11-29). Design calls made here (the owner may overrule): history follows renames and is paged; blame shows working-copy lines as "Uncommitted"; opening a history row shows that commit's diff of the file and Esc returns to the list; no blame options (ignore whitespace, move detection) and no "blame the parent" yet.

## Global Constraints

- Mac gate after every task: `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings && pnpm test && pnpm build`. Counts at the base commit 87b5eca: app 50, core lib 317 + 5 ignored, gen-synthetic 3, conflicts 16, rebase 32, restore 5, pnpm 482 (plus the tests each task adds; no existing test removed). Never run `cargo fmt --all`. Cargo needs `export PATH="/opt/homebrew/opt/rustup/bin:$PATH"`.
- Windows target stays clean (tasks that touch Rust): `cargo check --workspace --tests --target x86_64-pc-windows-gnu` and `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings` with a no-op `windres` shim directory on PATH (an existing one is at `/private/tmp/claude-501/shim`; recreate it as an executable script that exits 0 named `x86_64-w64-mingw32-windres` if missing).
- Git is the system `git` CLI through `GitRunner` with `Access::Read`; pass the file path after `--`; no new dependencies; never write to `~/code/team-repo`; tests use `testutil::TestRepo`.
- File paths cross the UI boundary as repo-relative strings with `/` separators (git's form). Reject empty paths, absolute paths and `..` components with the existing outside-the-repository wording (`wip::check_repo_path`, make it `pub(crate)` if needed). A `rev` argument is only ever a full 40-hex commit id (reject anything else).
- UI: tests start with `// @vitest-environment jsdom`; shortcuts and labels go through `src/keys` (`formatKey`) and `src/paths.ts` (`revealLabel`, `joinPath`), never hard-coded ⌘.
- Reads never block the UI: Tauri commands use the existing `blocking(...)` wrapper; the UI ignores a response that arrives after the request was superseded (same pattern as the commit details panel).

## Review Focus

1. **Renamed files.** History follows renames and each row carries the file's name at that commit; "Blame at this commit" uses that row's name, not the current one. Pinned in Tasks 4 and 7.
2. **Missing file / odd states.** A file that does not exist at the revision gives the plain message "`<path>` does not exist at that commit." (working copy: "…in the working copy."), never raw git stderr; a never-existing path gives an empty history, not an error. Pinned in Tasks 4 and 5.
3. **Uncommitted lines.** Blame of the working copy marks staged and unstaged edits as one "Uncommitted" group with no jump target (all-zero sha). Pinned in Tasks 5 and 8.
4. **Size and encoding.** Binary files, empty files, a last line without a newline, CRLF, invalid UTF-8 and very long lines do not break blame; files over 5 MiB or 50,000 lines return `too_large` instead of streaming megabytes to the UI. Pinned in Task 5, rendered in Task 8.
5. **Paths git treats specially.** Spaces, non-ASCII, quotes, a leading `-` and a name equal to a branch name work (the path always follows `--`). Pinned in Tasks 4 and 5.
6. **Stale answers and tab switches.** A slow history/blame response for a closed file view, an old commit or another repo must not overwrite the current one; the error banner belongs to its own repo. Pinned in Tasks 2 and 7.

---

### Task 1: Rebase message check follows git's rules (UI)

**Files:** Modify `src/rebase/todo.ts`, `src/rebase/flows.ts`; Test: `src/rebase/todo.test.ts`, `src/rebase/flows.test.ts` (whichever exist; create the missing one next to its subject).

**Why:** `onlyComments` (todo.ts) refuses any message whose non-blank lines all start with `#`, but git only drops them when `commit.cleanup` strips (default) and the comment character may differ. The core already checks with the real config (`rebase.rs` `cleanup_strips_comments` + `comment_prefix`, error `EMPTY_MSG`), so the UI check is both redundant and wrong for `commit.cleanup=verbatim`/`whitespace`/`scissors` and `core.commentChar`.

**Interfaces:** Produces: `onlyComments` is deleted. `problem(rows)` and `editMessageFlow` keep their signatures. A message that is empty or whitespace only is still refused client-side with `EMPTY_MSG`; a comment-only message is sent to the core, whose error text (`EMPTY_MSG`) surfaces through the normal error path.

- [ ] **Step 1: Write failing tests:** (a) `problem()` returns null for a reword whose message is `"# just a note\n"`; (b) `problem()` still returns `EMPTY_MSG` for `""` and `"   \n"`; (c) `editMessageFlow` with the message `"# note"` calls `runRewrite`'s op (the `EditCommit` Reword with that message) and does not toast `EMPTY_MSG`; (d) with `""` it does nothing (existing behaviour).
- [ ] **Step 2: Run** `pnpm test src/rebase`; Expected: (a) and (c) FAIL.
- [ ] **Step 3: Implement:** remove `onlyComments` and its two uses (`todo.ts` problem(), `flows.ts` editMessageFlow); keep the whitespace check.
- [ ] **Step 4: Run** `pnpm test && pnpm build`; Expected: PASS.
- [ ] **Step 5: Commit** `fix(ui): leave comment-only rebase messages to the core, which reads commit.cleanup and commentChar`

### Task 2: Error banners belong to their repo; late errors of closed repos are dropped (UI)

**Files:** Modify `src/App.tsx`; Test: `src/App.test.tsx`.

**Why:** the banner is one global string, so a failure in repo A shows over repo B after switching tabs (the `named()` prefix only softens it), and a non-cancel error that arrives after its tab closed still sets the banner (the success path is already guarded in `trackedRun`).

**Interfaces:** Produces: banner state `errors: Record<string, string>` keyed by repo root, plus the global key `""` for app-level failures (opening a tab, `run()` failures). The banner shows `errors[activeRoot] ?? errors[""]`. `opError(text, r)` stores under `r` (no repo-name prefix needed any more) and, when `r` is not the active root, also raises one toast `"<repo name>: <text>"` so a background failure is not silent. `opError` for a root that is no longer open (`openRoots.current`) does nothing. Dismiss clears only the shown entry. A successful `run()` clears the global entry (as today). Switching tabs never clears anything. Closing a tab (`closeRepoTab` / `release`) deletes that root's entry.

- [ ] **Step 1: Write failing tests** (App-level, mocked panes as the existing tests do): (a) an op error for repo A while A is active shows the banner; switching to B hides it; switching back shows it again; (b) an op error for B while A is active shows no banner for A but a toast naming B; switching to B shows B's banner; (c) dismiss clears only the active repo's entry; (d) a non-cancel op error whose root was already closed shows neither banner nor toast; (e) the existing "error banner clears after a successful action" test still passes unchanged; (f) closing a tab drops its entry (reopen shows no stale banner).
- [ ] **Step 2: Run** `pnpm test src/App.test.tsx`; Expected: (a)(b)(d)(f) FAIL.
- [ ] **Step 3: Implement** in `App.tsx` as specified (replace the single `error` state; update `onAdd`, `run`, `opError`, the banner JSX and `closeRepoTab`).
- [ ] **Step 4: Run** `pnpm test && pnpm build`; Expected: PASS.
- [ ] **Step 5: Commit** `fix(ui): per-repo error banners; ignore late errors of closed repos`

### Task 3: Remote folder keys cannot collide (UI)

**Files:** Modify `src/sidebar/SidePanel.tsx` (the `folderKey` uses at ~lines 247, 362, 368); Test: `src/sidebar/SidePanel.test.tsx`.

**Why:** remote folder keys are `remote:<root>\0<path>` with a child's path written as `<remote>/<branch path>`, so remote `a/b` (top folder `a/b`) and remote `a` with a branch folder `b` share the key `a/b`: toggling one toggles the other.

**Interfaces:** Produces: child folder keys of a remote use `\0` between the remote name and the branch path (`folderKey("remote", `${name}\0${path}`)`); the top folder key stays `folderKey("remote", name)`. Old saved child keys are simply not found (those folders return to the default open state): no migration.

- [ ] **Step 1: Write the failing test:** two remotes named `a` (with branch `b/x`) and `a/b` (with branch `x`): collapsing the folder `b` under `a` leaves the `a/b` remote's folder open, and vice versa; both survive a re-render and are stored under different keys in the saved state.
- [ ] **Step 2: Run** `pnpm test src/sidebar`; Expected: FAIL.
- [ ] **Step 3: Implement** the key change.
- [ ] **Step 4: Run** `pnpm test && pnpm build`; Expected: PASS.
- [ ] **Step 5: Commit** `fix(ui): remote branch folder keys no longer collide for remote names containing "/"`

### Task 4: Core file history

**Files:** Create `crates/gitlane-core/src/filehist.rs`; Modify `crates/gitlane-core/src/lib.rs` (`pub mod filehist;`), `crates/gitlane-core/src/wip.rs` (only to expose `check_repo_path` as `pub(crate)`); Test: unit tests in `filehist.rs`.

**Interfaces:** Produces (all `serde::Serialize`, `Clone`, `Debug`):
- `pub struct FileCommit { pub sha: String, pub summary: String, pub author: String, pub time: i64, pub path: String, pub status: String, pub old_path: Option<String> }` — `path` is the file's name at that commit; `status` is `"A"`, `"M"`, `"D"` or `"R"` (rename; `old_path` set); times are author seconds.
- `pub struct FileHistory { pub commits: Vec<FileCommit>, pub more: bool }`
- `pub const HISTORY_PAGE: usize = 200;`
- `pub fn file_history(runner: &GitRunner, root: &Path, path: &str, rev: Option<&str>, skip: usize) -> Result<FileHistory, GitError>` — newest first from `rev` (None = HEAD; unborn HEAD gives an empty list), `HISTORY_PAGE` rows after skipping `skip`, `more` true when another page exists. Uses `git log --follow --name-status -z`-style parsing with an explicit format (sha, author name, author time, subject), `-n HISTORY_PAGE+1 --skip=skip`, and the path after `--`. Invalid path/rev → `plain_error` with the existing outside-the-repository text / a "not a commit id" message.

- [ ] **Step 1: Write failing tests** (real git via `TestRepo`): (a) a file with 3 commits lists them newest first with `status` `A` for the first and `M` after; (b) a rename (`git mv`) shows `R` with `old_path` and older rows carry the OLD name in `path`; (c) a file deleted and re-added lists both with `D` and `A`; (d) a never-existing path gives `commits: []`; (e) paging: with `HISTORY_PAGE` shrunk through a test-only parameter or 205 commits (fast `fast-import` helper in `testutil` if one exists, otherwise a loop), the first page has 200 rows and `more == true`, `skip=200` returns the rest with `more == false`; (f) a merge commit that did not change the file is not listed; (g) path with spaces, non-ASCII and a leading `-` works; (h) `rev` limits the walk to history reachable from that commit; (i) an unborn HEAD gives an empty list; (j) `..`/absolute paths and a non-hex rev are refused.
- [ ] **Step 2: Run** `cargo test -p gitlane-core filehist::`; Expected: FAIL (module missing).
- [ ] **Step 3: Implement** `file_history` and its parser.
- [ ] **Step 4: Run** the Mac gate and the Windows-target check/clippy; Expected: PASS.
- [ ] **Step 5: Commit** `feat(core): file history following renames`

### Task 5: Core blame

**Files:** Modify `crates/gitlane-core/src/filehist.rs`; Test: unit tests in the same file.

**Interfaces:** Produces:
- `pub struct BlameChunk { pub sha: String, pub start: u32, pub count: u32, pub author: String, pub time: i64, pub summary: String, pub path: String, pub boundary: bool, pub uncommitted: bool }` — consecutive final lines `start..start+count` (1-based) from the same commit and consecutive original lines; `sha` is 40 zeros and `uncommitted` true for lines not yet committed; `path` is the file's name in that commit.
- `pub struct Blame { pub chunks: Vec<BlameChunk>, pub lines: Vec<String>, pub too_large: bool, pub binary: bool }` — `lines` are the file's lines at the blamed state, lossily decoded, without the line terminator (`\r` kept off the end of CRLF lines is NOT stripped: keep the text exactly, minus the final `\n`).
- `pub const BLAME_MAX_BYTES: usize = 5 * 1024 * 1024;` `pub const BLAME_MAX_LINES: usize = 50_000;`
- `pub fn blame(runner: &GitRunner, root: &Path, path: &str, rev: Option<&str>) -> Result<Blame, GitError>` — `rev` None blames the working copy (`git blame --porcelain -- path`, so staged and unstaged edits show as uncommitted); `Some(sha)` blames that commit's version (`git blame --porcelain <sha> -- path`). Size is checked before blaming (`cat-file -s <rev>:<path>` or the working file's metadata); over a cap returns `too_large: true` with empty `chunks`/`lines`; a NUL byte in the content returns `binary: true` the same way. A path absent at the revision returns a plain error `"<path> does not exist at that commit."` (working copy: `"<path> does not exist in the working copy."`).

- [ ] **Step 1: Write failing tests:** (a) a 3-line file from two commits gives chunks with the right shas, `start`/`count`, authors, summaries; (b) an unstaged edit and a staged edit both appear as one uncommitted style (`uncommitted == true`, all-zero sha) while `rev=Some(HEAD)` shows none; (c) a rename keeps blaming lines to the pre-rename commits and `path` carries the old name for them; (d) the root commit's lines are `boundary == true` only when git reports it (assert what git reports on this repo); (e) empty file: no chunks, no lines, no error; (f) last line without a trailing newline; (g) a CRLF file keeps the `\r` in `lines`; (h) invalid UTF-8 bytes do not fail; (i) binary file → `binary: true`; (j) a file larger than the line cap (use a test-only smaller constant through a parameterised inner function) → `too_large`; (k) missing path at rev / in the working copy gives the two exact messages; (l) path with spaces, non-ASCII and a leading `-`; (m) `..`/absolute/non-hex-rev refused.
- [ ] **Step 2: Run** `cargo test -p gitlane-core filehist::`; Expected: new tests FAIL.
- [ ] **Step 3: Implement** the `--porcelain` parser (header line `<sha> <orig> <final> [<n>]`, header fields only on a commit's first appearance — cache them by sha — and a `\t`-prefixed content line), grouping into chunks.
- [ ] **Step 4: Run** the Mac gate and the Windows-target check/clippy; Expected: PASS.
- [ ] **Step 5: Commit** `feat(core): blame of a file at a commit or in the working copy`

### Task 6: Commands and TypeScript API

**Files:** Modify `src-tauri/src/commands.rs`, `src-tauri/src/lib.rs` (register), `src/api.ts`, `src/types.ts`; Test: `src/api.test.ts` (create if no api test exists; follow how other wrappers are tested) and a Rust test in `commands.rs` only if neighbouring read commands have one.

**Interfaces:** Consumes Tasks 4 and 5. Produces:
- Rust: `#[tauri::command] pub async fn file_history(root: String, path: String, rev: Option<String>, skip: usize) -> Result<FileHistory, String>` and `pub async fn file_blame(root: String, path: String, rev: Option<String>) -> Result<Blame, String>` (use `blocking(...)` and `runner()?`, errors as `e.to_string()`).
- TS types in `src/types.ts` mirroring the Rust structs exactly (field names as serialised): `FileCommit`, `FileHistory`, `BlameChunk`, `Blame`.
- `src/api.ts`: `export const fileHistory = (root: string, path: string, rev: string | null, skip: number) => invoke<FileHistory>("file_history", { root, path, rev, skip })` and `export const fileBlame = (root: string, path: string, rev: string | null) => invoke<Blame>("file_blame", { root, path, rev })`.

- [ ] **Step 1: Write the failing test:** each wrapper calls `invoke` with the command name and exactly those argument names (mock `@tauri-apps/api/core`).
- [ ] **Step 2: Run** `pnpm test`; Expected: FAIL.
- [ ] **Step 3: Implement** the commands, registration, types and wrappers.
- [ ] **Step 4: Run** the full Mac gate and the Windows-target check/clippy; Expected: PASS.
- [ ] **Step 5: Commit** `feat: file_history and file_blame commands and API`

### Task 7: File view shell and history list (UI)

**Files:** Create `src/fileview/FileView.tsx`, `src/fileview/FileHistoryList.tsx`, `src/fileview/useFileHistory.ts`; Modify `src/App.tsx`, `src/App.css`, `src/details/CommitDetails.tsx`, `src/wip/WipPanel.tsx`, `src/keys/actions.ts` only if a shortcut is added (none planned); Test: `src/fileview/FileView.test.tsx`, `src/fileview/FileHistoryList.test.tsx`, additions to `src/App.test.tsx`, `CommitDetails` and `WipPanel` tests.

**Interfaces:**
- Consumes: `fileHistory(root, path, rev, skip)` (Task 6), `Avatar` (`src/components/Avatar.tsx`), `commitFiles`/the existing `DiffSource` of `src/diff/DiffView.tsx`, `formatTime`-style helpers used by the graph rows.
- Produces: `export interface FileViewState { path: string; rev: string | null; mode: "history" | "blame" }` (in `FileView.tsx`); `<FileView root state onMode onClose onShowCommit onOpenDiff />` where `onShowCommit(sha)` selects the commit in the graph and clears the file view, and `onOpenDiff(sha, path)` opens that commit's diff of `path` (App maps it to `setDiff({ source: { kind: "commit", sha, parent: null, file } })`, finding the `FileChange` for `path` through `commitFiles(root, sha, null)`; when the file is not in the list, toast "That commit does not change this file" and do nothing). The blame mode renders `null` for now (a placeholder `data-testid="blame-slot"`), Task 8 fills it.
- App: state `fileView: FileViewState | null` next to `diff`/`conflict`; the centre shows the diff if open, else the file view if set, else the graph (the graph stays mounted but hidden in both cases, as for the diff); the existing `closeView` action closes the diff first, then the file view; the file view clears when `root` changes (not when `selectedSha` changes).
- Entry points: the file context menus in `CommitDetails.tsx` and `WipPanel.tsx` gain "File history" (opens `{ path, rev, mode: "history" }`: from a commit's file list `rev` is that commit's sha, from the working copy `rev` is null) and "Blame" (the same with `mode: "blame"`). A history row's menu offers "Show in graph" and "Blame at this commit" (`{ path: row.path, rev: row.sha, mode: "blame" }`); the row click opens the diff; Enter on a focused row does the same.
- `FileHistoryList` rows: avatar + author, subject, short date, short sha, a `R` badge with the old name for renames; a "Load more" button when `more`; "No history for this file." when empty; the error text in a `role="alert"`. `useFileHistory(root, path, rev)` returns `{ commits, more, loading, error, loadMore }` and ignores a response whose request was superseded.

- [ ] **Step 1: Write failing tests:** hook: loads page 1, `loadMore` appends with `skip` = rows so far, a slow first response after a second call is ignored, error surfaces; list: rows render with avatar/author/subject/sha, rename badge, empty state, load more button, row click and Enter call `onOpenDiff`, "Blame at this commit" calls `onMode` with the row's own path/rev; App: choosing "File history" in the commit file menu shows the file view and hides the graph, Esc closes the diff first then the view, changing repo clears it; CommitDetails/WipPanel menus list the new entries.
- [ ] **Step 2: Run** `pnpm test`; Expected: FAIL.
- [ ] **Step 3: Implement** the components, hook, App wiring, menu entries and CSS.
- [ ] **Step 4: Run** `pnpm test && pnpm build`; Expected: PASS.
- [ ] **Step 5: Commit** `feat(ui): file history view opened from the file menus`

### Task 8: Blame view and docs (UI)

**Files:** Create `src/fileview/BlameView.tsx`, `src/fileview/useBlame.ts`; Modify `src/fileview/FileView.tsx` (fill the blame slot), `src/App.css`, `docs/measurements.md` (owner checklist entries), `README.md` (one line in the feature list if there is one); Test: `src/fileview/BlameView.test.tsx`, `src/fileview/useBlame.test.ts`.

**Interfaces:**
- Consumes: `fileBlame(root, path, rev)` (Task 6), `Avatar`, `useVirtualRows` (see `src/diff/DiffView.tsx` for how it is used with fixed row heights).
- Produces: `<BlameView root path rev onShowCommit />` and `useBlame(root, path, rev) -> { blame: Blame | null; loading: boolean; error: string | null }` (superseded responses ignored). Rendering: one virtualised row per file line (fixed height 20 px, `white-space: pre`, horizontal scroll for long lines, no wrapping); the first row of each chunk shows avatar + author, short date and short sha in a left gutter (later rows of the chunk show only a coloured bar), the chunk's commit gets a stable hue from its sha for the bar, hovering the gutter shows the summary and full date; clicking the sha (or Enter on it) calls `onShowCommit(sha)`; an uncommitted chunk shows "Uncommitted" and is not clickable; `binary`, `too_large` (text: "This file is larger than 5 MiB or 50,000 lines, so blame is not shown.") and an empty file ("This file is empty.") have their own messages; the header of the file view shows the `rev` as a short sha ("at 1234abc") or "working copy".

- [ ] **Step 1: Write failing tests:** hook (loading, success, superseded response ignored, error); view: chunk header only on the first row, uncommitted label and non-clickable, sha click calls `onShowCommit` with the full sha, binary / too_large / empty / error messages, long files render only the visible window of rows (assert the DOM row count stays small for 10,000 lines), CRLF `\r` is not shown as an extra glyph (strip a trailing `\r` for display only).
- [ ] **Step 2: Run** `pnpm test`; Expected: FAIL.
- [ ] **Step 3: Implement** the view, hook, the FileView wiring (History | Blame switch keeps `path`/`rev`) and CSS; add to `docs/measurements.md` an owner checklist for the file views: history of a renamed file; blame of the working copy with a staged and an unstaged edit; blame at a commit from the history list; a file larger than the cap; keyboard use (Tab to rows, Enter, Esc); scrolling a 10,000-line file smoothly on the big team repo (read-only).
- [ ] **Step 4: Run** `pnpm test && pnpm build` and the Rust gate; Expected: PASS.
- [ ] **Step 5: Commit** `feat(ui): blame view with gutter, uncommitted lines and size limits`

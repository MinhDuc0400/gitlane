# Phase 4 — Conflicts Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** When a merge, rebase, cherry-pick, revert or stash pop stops on a conflict, Gitlane lists the conflicted files with their type, resolves text conflicts per chunk in a three-pane editor, resolves other conflicts by picking a side, marks files resolved, and continues, skips or aborts from the banner — so conflicts are resolved fully in the app.

**Architecture:** The core lists conflicts from index stages (`git ls-files -u`), so the type comes from which of stages 1/2/3 exist. It reads the two sides from stages 2 and 3 and the editor's starting text from the working-tree file, which already holds git's conflict markers and any edits the user made in a terminal. Two new `Op` variants write through `Sessions::write_op`: `ResolveFile` writes the edited text and stages it, refusing leftover conflict markers; `TakeSide` checks out one side (or deletes the file when that side has no version) and stages it. The UI is a centre-area view like the diff: a text conflict shows a three-pane editor (ours and theirs read-only, output editable on CodeMirror 6), with per-chunk take-ours / take-theirs / take-both on the chunk under the cursor; file-level conflicts show pick-a-side buttons. The chunk parser is pure TypeScript and is tested on its own.

**Tech Stack:** Rust (Homebrew rustup), git CLI via `GitRunner`; Tauri 2; React 18 + TypeScript + Vite; `@codemirror/state` and `@codemirror/view` (new, see Global Constraints); Vitest + Testing Library.

**Spec:** `docs/superpowers/specs/2026-11-24-git-gui-design.md` — Goal 6 (merge-conflict editor); "How it's built" → "Conflict editor (custom-built)"; "Operation in progress"; "Performance target" (peak 450 MB with the conflict editor open); Phase 4. Format model: `docs/superpowers/plans/2026-11-25-phase-3-history-rewriting.md`.

## Builder calls (owner may override)

1. **Editor source is the working-tree file, not a fresh `git merge-file` rendering.** The spec says the chunks are "equivalent to `git merge-file --diff3`". Git already wrote the markers into the file, and the user may have resolved some chunks in a terminal before opening Gitlane. Starting from the file keeps those edits; re-rendering from stages would silently discard them on Mark resolved. Side panes still come from stages 2 and 3. The `|||||||` base section is parsed when present and ignored when absent.
2. **Text editor only for "both modified" text conflicts.** The spec lists "added-by-both" under file-level conflicts, so `BothAdded` is pick-a-side. A conflict where any side is binary or not UTF-8 is also pick-a-side.
3. **Renames have no separate type.** A rename/delete or rename/modify conflict shows up as the stage pattern of the path git reports (modified-vs-deleted, or added-by-one-side), so it gets the pick-a-side choice the spec describes. Spec wording covers this.
4. **Side panes show the full stage text, not highlighted chunk ranges.** Mapping chunk lines back into the two stage files needs a line-level diff; the chunk text is visible inline in the output pane's markers. Revisit if the owner finds it hard to read.
5. **CodeMirror 6 core packages only.** `@codemirror/state` and `@codemirror/view`, exact-pinned. `@codemirror/merge` is not used: the spec notes it is two-way only.
6. **Cursor-chunk actions.** Take ours / take theirs / take both apply to the conflict block containing the cursor. Previous and Next move the cursor between blocks. There is no per-chunk button widget inside the editor.
7. **Continue is not gated in Gitlane.** Git refuses `--continue` while unmerged paths remain, and its own message is shown verbatim in the existing error path.
8. **Deleting a file confirms first.** A file-level choice that has no side to keep (the file is deleted) asks with `confirmAction`. Overwriting with one side does not ask: the other side stays in Git's history.
9. **Memory is measured by the owner.** The conflict editor's peak is checked with `pnpm measure` at the end of the phase, as the owner checklist says. It is not automated here.

## Global Constraints

- macOS on Apple Silicon only. Names: product `Gitlane`, app crate `gitlane` (lib `gitlane_lib`), core crate `gitlane-core` (lib `gitlane_core`). One window, one web view.
- `cargo` needs `export PATH="/opt/homebrew/opt/rustup/bin:$PATH"` in every shell. Core integration tests run under `cargo test --workspace` (feature unification; Phase 3 ruling R2).
- Every `git` call goes through `GitRunner`. Reads use `Access::Read`; everything that changes a repo uses `Access::Write`. Paths go after `--` with `--literal-pathspecs`. Every write runs inside `Sessions::write_op` through `run_op`.
- **Spec, verbatim:** "file-level conflicts: modified-vs-deleted, added-by-both, renamed, and binary files get a pick-a-side choice (keep ours / keep theirs / delete), not the text editor; mark resolved; Continue / Skip / Abort the operation."
- **Spec, verbatim:** "The Rust core reads index stages 1/2/3 (base, ours, theirs) … the UI renders three CodeMirror panes and applies per-chunk choices to the output pane."
- **Spec, verbatim:** "Peak target: with a large diff (`package-lock.json`) or the conflict editor open: no more than **450 MB**, and back under the idle target within a minute of closing it."
- Dependencies: `@codemirror/state` and `@codemirror/view` may be added, exact-pinned to a version at least two weeks old. No other new dependencies. `@codemirror/merge` is not allowed (builder call 5).
- Destructive actions confirm first (spec): a file-level choice that deletes a file uses `confirmAction`. Failures show git's error verbatim.
- **Never write to `~/code/team-repo`.** Write operations are tested only on throwaway `TestRepo`s, with a bare `TestRepo` as the remote where a remote is needed.
- Exact strings (core produces them; UI shows them as given):
  `REMAINING_MARKERS` = `The file still has conflict markers; nothing was changed.`;
  `NOT_CONFLICTED` = `{path} is not in conflict.`;
  `NOT_TEXT` = `This conflict is not a text conflict; pick a side instead.`
- Conflict-marker rule (core and UI, identical): a line whose text, with a trailing `\r` removed, starts with `<<<<<<<` followed by end of line or a space, or starts with `>>>>>>>` followed by end of line or a space, is a leftover marker. A line that is only `=======` or `|||||||` is not, by itself, a leftover marker (Markdown underlines are legitimate).
- UI: dark theme; no new UI libraries beyond the two CodeMirror packages; menus via `src/menu.ts`; confirmations via `confirmAction`. DOM tests start with `// @vitest-environment jsdom` and mock `./api`, `@tauri-apps/api/event`, `./menu` as `src/App.test.tsx` does. `localStorage` access is in try/catch.

## Review Focus

1. **Edits already made in the working copy survive a resolve.** A file where the user already resolved one chunk in a terminal (or a `git add` of a partial edit) opens with that edit kept, and Mark resolved writes exactly what the editor shows (Task 2 `editor_source_is_working_file`, Task 6 `opens_with_working_file_text`).
2. **Line endings and missing final newline are byte-exact.** A CRLF file and a file with no final newline come back byte-for-byte when resolved with no edits (Task 2 `resolve_keeps_crlf_and_no_final_newline`; Task 6 `crlf_file_keeps_crlf_on_save`).
3. **Legitimate `=======` lines don't block Mark resolved.** A Markdown file with a `=======` underline resolves; a leftover `<<<<<<<` does not (Task 2 `markdown_underline_is_not_a_marker`, Task 5 `markdown_underline_not_leftover`).
4. **Binary and non-UTF-8 conflicts never open the text editor.** They get pick-a-side only, and taking a side writes the blob's exact bytes (Task 1 `binary_and_non_utf8_are_file_level`; Task 3 `take_side_binary_is_byte_exact`).
5. **Deleting a side leaves no stale index entry.** Taking the side that has no version removes the path from the index and the working copy, and `git ls-files -u` no longer lists it (Task 3 `take_side_deleted_side_removes_path`).

---

## File Structure

| File | Responsibility |
|---|---|
| `crates/gitlane-core/src/conflicts.rs` (new) | `ConflictKind`, `ConflictFile`, `Side`, `ConflictDoc`, `conflict_files`, `conflict_doc`, `write_resolution`, `take_side`, `has_leftover_markers` |
| `crates/gitlane-core/src/ops.rs` | `Op::ResolveFile`, `Op::TakeSide` |
| `crates/gitlane-core/src/lib.rs` | `pub mod conflicts;` |
| `crates/gitlane-core/tests/conflicts.rs` (new) | End-to-end conflicts through `run_op` (merge, rebase, cherry-pick, stash pop) |
| `src-tauri/src/commands.rs`, `src-tauri/src/lib.rs` | `conflict_files`, `conflict_doc` commands |
| `src/types.ts`, `src/api.ts` | Conflict types, `Op` variants, api wrappers |
| `src/conflicts/chunks.ts` (new) | Pure parser: blocks, applying a choice, leftover markers |
| `src/conflicts/cmPane.ts` (new) | The only module that imports CodeMirror: `createPane` |
| `src/conflicts/ConflictView.tsx` (new) | Centre view: text editor (three panes + toolbar) or pick-a-side panel |
| `src/conflicts/kindLabel.ts` (new) | Labels for kinds and the file-level choices |
| `src/App.tsx`, `src/wip/WipPanel.tsx`, `src/banner/OperationBanner.tsx` | Open the view from the conflicted list and banner |
| `docs/measurements.md` | Phase 4 owner checklist (including the peak with the editor open) |

---

### Task 1: Conflict listing and kinds

**Files:**
- Create: `crates/gitlane-core/src/conflicts.rs`
- Modify: `crates/gitlane-core/src/lib.rs` (add `pub mod conflicts;`)

**Interfaces:**
- Produces:
  ```rust
  #[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
  pub enum Side { Ours, Theirs }

  #[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
  pub enum ConflictKind {
      BothModified, BothAdded, BothDeleted,
      ModifiedByUsDeletedByThem, DeletedByUsModifiedByThem,
      AddedByUs, AddedByThem, Submodule,
  }

  #[derive(Serialize, Clone, Debug, PartialEq)]
  pub struct ConflictFile { pub path: String, pub kind: ConflictKind, pub text: bool }

  pub fn conflict_files(runner: &GitRunner, root: &Path) -> Result<Vec<ConflictFile>, GitError>
  ```
  `text` is true only for `BothModified` where the stage-2 and stage-3 blobs contain no NUL byte and are valid UTF-8.

- [ ] **Step 1: Write the failing tests** in `conflicts.rs` (`#[cfg(test)] mod tests`, `TestRepo`, `rn()` as in `ops.rs` tests):
  `kinds_from_stages` — for each kind, build the conflict and assert `conflict_files` returns that path with that kind. Both-modified and both-added come from a real conflicting `merge`; modified-by-us/deleted-by-them and deleted-by-us/modified-by-them come from a `git rm` on one side and an edit on the other; the rest are built as in the next paragraph. Assert the sorted list.
  `binary_and_non_utf8_are_file_level` — a both-modified path whose stage-2 blob contains `\0` and another whose blob is `[0xff, 0x0a]` both return `text == false`; a plain text both-modified returns `text == true`.
  `no_conflicts_is_empty` — a clean repo returns `vec![]`.
  Build the conflicts by hand with `git update-index --index-info` (lines `<mode> <sha> <stage>\t<path>`, blobs from `git hash-object -w --stdin`) where a merge cannot produce the shape: one-sided added (stage 2 only, or 3 only), both deleted (stage 1 only), submodule (mode `160000`). Use real `merge` for both-modified and both-added.
- [ ] **Step 2: Run** `cargo test -p gitlane-core --features testutil conflicts` — expect FAIL (module missing).
- [ ] **Step 3: Implement.** `conflict_files` runs `ls-files -u -z` (`Access::Read`). Each NUL-separated record is `<mode> SP <sha> SP <stage> TAB <path>`. Group by path; map the set of stages (and the mode `160000` for submodules) to the kind:
  `{1,2,3}`→BothModified, `{2,3}`→BothAdded, `{1}`→BothDeleted, `{1,2}`→ModifiedByUsDeletedByThem, `{1,3}`→DeletedByUsModifiedByThem, `{2}`→AddedByUs, `{3}`→AddedByThem, mode 160000→Submodule (wins over the stage mapping). For `BothModified` only, read the stage-2 and stage-3 blobs (`git cat-file -p <sha>` through `GitRunner`, `Access::Read`) to set `text`. Sort by path.
- [ ] **Step 4: Run** `cargo test -p gitlane-core --features testutil conflicts` — expect PASS; `cargo clippy --workspace --all-targets -- -D warnings` clean.
- [ ] **Step 5: Commit** `feat(core): list conflicted files with their type`.

---

### Task 2: Conflict document and resolution write

**Files:**
- Modify: `crates/gitlane-core/src/conflicts.rs`

**Interfaces:**
- Consumes: Task 1 `ConflictFile`, `conflict_files`.
- Produces:
  ```rust
  #[derive(Serialize, Clone, Debug, PartialEq)]
  pub struct ConflictDoc { pub file: ConflictFile, pub ours: String, pub theirs: String, pub output: String }

  pub fn has_leftover_markers(text: &str) -> bool
  pub fn conflict_doc(runner: &GitRunner, root: &Path, path: &str) -> Result<ConflictDoc, GitError>
  pub fn write_resolution(runner: &GitRunner, root: &Path, path: &str, content: &str) -> Result<(), GitError>
  ```
  `conflict_doc`: the path must be in `conflict_files`; if its `text` is false, error `NOT_TEXT`. `ours` / `theirs` are the stage-2 and stage-3 text (`git show :2:<path>` / `:3:<path>`, `Access::Read`). `output` is the working-tree file `root/<path>` read as UTF-8, byte-exact (no line-ending normalization).
  `write_resolution`: the path must be in conflict (else `NOT_CONFLICTED`); if `has_leftover_markers(content)`, error `REMAINING_MARKERS` and write nothing; otherwise write `content` bytes to `root/<path>` and run `git add -- <path>` (`Access::Write`).

- [ ] **Step 1: Write the failing tests** in `conflicts.rs`:
  `editor_source_is_working_file` — a text conflict in which the user has already replaced the first marker block by hand in the working file: `conflict_doc(...).output` equals the file on disk (not a re-rendering); `ours`/`theirs` equal the stage texts.
  `resolve_keeps_crlf_and_no_final_newline` — a CRLF file with no final newline; `write_resolution(path, doc.output)` with no edits; the file bytes on disk are unchanged and the index holds the same blob as the content (`git ls-files -s`); no unmerged entry remains.
  `markdown_underline_is_not_a_marker` — `has_leftover_markers("Title\n=======\n")` is false; `write_resolution` with that content succeeds.
  `leftover_marker_refused_and_nothing_written` — content with a `<<<<<<< HEAD` line: `write_resolution` returns `REMAINING_MARKERS`, the file on disk is unchanged, and the path is still unmerged.
  `not_text_and_not_conflicted_errors` — `conflict_doc` on a binary conflict returns `NOT_TEXT`; `write_resolution` on a clean file returns `"f is not in conflict."`.
- [ ] **Step 2: Run** `cargo test -p gitlane-core --features testutil conflicts` — expect FAIL.
- [ ] **Step 3: Implement** as specified. `has_leftover_markers` applies the Global Constraints rule to each line split on `\n` with a trailing `\r` removed.
- [ ] **Step 4: Run** the same test command — expect PASS; clippy clean.
- [ ] **Step 5: Commit** `feat(core): conflict document and resolution write`.

---

### Task 3: Take a side, and the two conflict ops

**Files:**
- Modify: `crates/gitlane-core/src/conflicts.rs`, `crates/gitlane-core/src/ops.rs`
- Create: `crates/gitlane-core/tests/conflicts.rs`
- Modify: `crates/gitlane-core/Cargo.toml` (add `[[test]] name = "conflicts"` with `required-features = ["testutil"]`, as `rebase` has)

**Interfaces:**
- Consumes: Task 1 `ConflictFile`, `Side`; Task 2 `write_resolution`.
- Produces:
  ```rust
  pub fn take_side(runner: &GitRunner, root: &Path, path: &str, side: Side) -> Result<(), GitError>
  // Op (ops.rs), both OpClass::Local:
  Op::ResolveFile { path: String, content: String }
  Op::TakeSide { path: String, side: Side }
  ```
  JSON: `{"kind":"ResolveFile","path":"f","content":"…"}`, `{"kind":"TakeSide","path":"f","side":"Ours"}`.
  `take_side`: the path must be in conflict. If the chosen side's stage exists, `git checkout --ours|--theirs -- <path>` then `git add -- <path>`. If it does not exist, `git rm -q -f -- <path>` (removes it from the index and the working copy). Both `Access::Write`.
  `Op::ResolveFile` dispatches to `write_resolution`; `Op::TakeSide` to `take_side`.

- [ ] **Step 1: Write the failing tests:**
  `take_side_text_and_binary` — a both-modified text conflict: `TakeSide Theirs` leaves the file equal to the theirs text and no unmerged entry; a binary conflict: `TakeSide Ours` writes the ours blob's exact bytes (compare with `git show :2:path` bytes).
  `take_side_deleted_side_removes_path` — ModifiedByUsDeletedByThem: `TakeSide Theirs` removes the file from disk; `git ls-files -u` lists nothing for it; `git status --porcelain` has no unmerged entry.
  `take_side_keep_modified_side` — same conflict, `TakeSide Ours` keeps the file with the ours content.
  `ops_dispatch_and_json` — in `ops.rs` `op_json_shape`: the two JSON shapes round-trip; `class()` is `Local`. In `tests/conflicts.rs`: `ResolveFile` through `run_op` on a merge conflict makes the path resolved.
- [ ] **Step 2: Run** `cargo test -p gitlane-core --features testutil` — expect FAIL.
- [ ] **Step 3: Implement** `take_side`, the two `Op` variants and their dispatch (`dispatch` in `ops.rs`).
- [ ] **Step 4: Run** `cargo test --workspace` and clippy — expect PASS.
- [ ] **Step 5: Commit** `feat(core): take a side of a conflict and resolve from the editor`.

---

### Task 4: App commands and TypeScript plumbing

**Files:**
- Modify: `src-tauri/src/commands.rs`, `src-tauri/src/lib.rs`, `src/types.ts`, `src/api.ts`

**Interfaces:**
- Consumes: Tasks 1–3.
- Produces (Tauri, read-only, `blocking(...)` like `commit_files`):
  `conflict_files(root: String) -> Result<Vec<ConflictFile>, String>`;
  `conflict_doc(root: String, path: String) -> Result<ConflictDoc, String>`.
- TS (`src/types.ts`): `ConflictKind` (string union of the eight names), `ConflictFile { path; kind; text }`, `ConflictDoc { file; ours; theirs; output }`, `Side = "Ours" | "Theirs"`; `Op` gains `{ kind: "ResolveFile"; path: string; content: string }` and `{ kind: "TakeSide"; path: string; side: Side }`.
- TS (`src/api.ts`): `conflictFiles(root: string): Promise<ConflictFile[]>`, `conflictDoc(root: string, path: string): Promise<ConflictDoc>`.

- [ ] **Step 1: Write the failing test** `commands_serialize_conflict_types` (Rust, `commands.rs` tests): a `TestRepo` merge conflict; `serde_json::to_value` of `ConflictFile` and `ConflictDoc` has exactly the keys the TS types declare; `kind` is the string `"BothModified"`.
- [ ] **Step 2: Run** `cargo test -p gitlane` — expect FAIL (no function).
- [ ] **Step 3: Implement**; register both commands in `lib.rs`.
- [ ] **Step 4: Run** `cargo test --workspace && pnpm test && pnpm build` — expect PASS.
- [ ] **Step 5: Commit** `feat(app): conflict_files and conflict_doc commands`.

---

### Task 5: Chunk parser (pure TypeScript)

**Files:**
- Create: `src/conflicts/chunks.ts`, `src/conflicts/chunks.test.ts`

**Interfaces:**
- Produces:
  ```ts
  export type Choice = "ours" | "theirs" | "both";
  export interface Block {
    /** Character offset of the block's `<<<<<<<` line start. */
    from: number;
    /** Offset just past the block's `>>>>>>>` line, including its line break if any. */
    to: number;
    /** Lines between `<<<<<<<` and `|||||||`/`=======`, with their original line breaks. */
    ours: string;
    /** The `|||||||` section, or null when the file is merge-style. */
    base: string | null;
    theirs: string;
    /** True when the block has no matching `=======` or `>>>>>>>`. */
    malformed: boolean;
  }
  export function parseBlocks(text: string): Block[];
  export function applyChoice(text: string, block: Block, choice: Choice): string;  // replaces text[from,to)
  export function blockAt(blocks: Block[], offset: number): number;                 // index, or -1
  export function hasLeftoverMarkers(text: string): boolean;                       // Global Constraints rule
  ```
  `both` = ours then theirs. Marker lines are detected after removing a trailing `\r`; the marker rule is the one in Global Constraints. A `<<<<<<<` line starts a block; the first following `=======` (or `|||||||` before it) and the next `>>>>>>>` close it.

- [ ] **Step 1: Write the failing tests** in `chunks.test.ts`: `two_blocks_parsed_in_order` (ours/theirs text exact, `base` null); `diff3_base_section` (base present, excluded from ours); `choices` (each of ours, theirs, both on the first block of two leaves the other block untouched, and the result for both is ours then theirs); `crlf_markers` (a block whose lines end `\r\n` is parsed and `applyChoice` keeps the `\r\n`); `malformed_block` (no `>>>>>>>`: `malformed === true`, `hasLeftoverMarkers` true); `markdown_underline_not_leftover` (`hasLeftoverMarkers("A\n=======\n")` false; `parseBlocks` returns none); `block_at_offsets` (offset inside block 2 returns 1; outside returns -1).
- [ ] **Step 2: Run** `pnpm test src/conflicts/chunks` — expect FAIL (module missing).
- [ ] **Step 3: Implement** `chunks.ts`.
- [ ] **Step 4: Run** `pnpm test src/conflicts/chunks` — expect PASS.
- [ ] **Step 5: Commit** `feat(ui): conflict chunk parser`.

---

### Task 6: Three-pane text editor

**Files:**
- Modify: `package.json` (add `@codemirror/state` and `@codemirror/view`, exact versions; see step 1)
- Create: `src/conflicts/cmPane.ts`, `src/conflicts/kindLabel.ts` (KIND_LABEL only; Task 7 adds `sideChoices`), `src/conflicts/ConflictView.tsx`, `src/conflicts/ConflictView.test.tsx`, `src/conflicts/conflicts.css`

**Interfaces:**
- Consumes: Task 4 `conflictDoc`, `api`; Task 5 `parseBlocks`, `applyChoice`, `blockAt`, `hasLeftoverMarkers`; `RunOp` from `src/ops/useOps.ts`.
- Produces:
  ```ts
  // cmPane.ts — the only module that imports CodeMirror
  export interface Pane {
    getText(): string;                  // state.sliceDoc() so the configured line separator is kept
    setText(text: string): void;
    cursor(): number;
    setCursor(offset: number): void;
    onChange(fn: (text: string) => void): void;
    destroy(): void;
  }
  export function createPane(parent: HTMLElement, opts: { text: string; readOnly: boolean; lineSeparator: "\n" | "\r\n" }): Pane;

  // ConflictView.tsx
  export interface ConflictViewProps { root: string; file: ConflictFile; run: RunOp; onClose: () => void }
  export function ConflictView(props: ConflictViewProps): JSX.Element;
  ```
  Layout: header (path, kind label from `kindLabel.ts`, Close); toolbar: Previous conflict, Next conflict, Take ours, Take theirs, Take both (act on the block at the output cursor; disabled when the cursor is outside any block or the block is malformed), Mark resolved (enabled when `!hasLeftoverMarkers(output)`); three columns: Ours (read-only), Theirs (read-only), Output (editable). The line separator is `"\r\n"` when the output contains `\r\n`, else `"\n"`.
  Mark resolved calls `run({ kind: "ResolveFile", path, content: output }, { stream: false })`, then `onClose()` on success.

- [ ] **Step 1: Add the dependencies.** Check the registry for the latest versions of `@codemirror/state` and `@codemirror/view` and their publish dates (`npm view @codemirror/view version time --json`); choose the newest version published at least two weeks before today (2026-11-28), and install with the exact version (`pnpm add --save-exact <pkg>@<version>`). Record the two versions in the report. If the registry is unreachable, stop and report.
- [ ] **Step 2: Write the failing tests** in `ConflictView.test.tsx`, with `vi.mock("./cmPane")` replacing `createPane` by a fake `Pane` that keeps text in memory and exposes `setCursor`: `opens_with_working_file_text` (the output pane's text equals `conflictDoc().output`); `take_theirs_replaces_block_at_cursor` (cursor inside block 1, Take theirs: output text has block 1 replaced and block 2 unchanged); `mark_resolved_disabled_with_markers` and `mark_resolved_sends_resolve_file` (`run` called with `{kind:"ResolveFile", path, content}` exactly equal to the output text); `crlf_file_keeps_crlf_on_save` (a CRLF output: the content sent to `run` keeps `\r\n`); `previous_next_move_cursor`; `close_button_calls_onClose`.
- [ ] **Step 3: Run** `pnpm test src/conflicts` — expect FAIL.
- [ ] **Step 4: Implement** `cmPane.ts` (`EditorView`, `EditorState.readOnly`, `EditorState.lineSeparator.of(...)`, `EditorView.updateListener` for `onChange`), `kindLabel.ts` (`KIND_LABEL` with the labels listed in Task 7), and `ConflictView.tsx`.
- [ ] **Step 5: Run** `pnpm test && pnpm build` — expect PASS. Then `npx vitest run src/conflicts` again.
- [ ] **Step 6: Commit** `feat(ui): three-pane text conflict editor`.

---

### Task 7: File-level pick-a-side panel and kind labels

**Files:**
- Modify: `src/conflicts/kindLabel.ts` (created in Task 6), `src/conflicts/kindLabel.test.ts`, `src/conflicts/ConflictView.tsx`, `src/conflicts/ConflictView.test.tsx`

**Interfaces:**
- Produces (added to `kindLabel.ts`; `KIND_LABEL` was created in Task 6):
  ```ts
  export function sideChoices(file: ConflictFile): { side: Side; label: string; deletes: boolean }[];
  ```
  `sideChoices`: for a file whose ours stage exists the Ours entry is "Keep ours" (`deletes: false`); when it doesn't it is "Delete" (`deletes: true`). The same for Theirs with "Keep theirs". `BothDeleted` gives one entry, Ours, labelled "Delete". Kinds that are not text editor kinds (every kind except `BothModified` with `text: true`) show the pick-a-side panel: the kind label, a one-line explanation ("Ours modified it; theirs deleted it."), and one button per entry. Stage presence comes from the kind: ours is absent for `DeletedByUsModifiedByThem`, `AddedByThem`, `BothDeleted`; theirs is absent for `ModifiedByUsDeletedByThem`, `AddedByUs`, `BothDeleted`; `Submodule` has both.

- [ ] **Step 1: Write the failing tests:** `kindLabel.test.ts` — every kind has its label; `sideChoices` for each kind (ModifiedByUsDeletedByThem gives Keep ours and Delete(theirs); BothDeleted gives one Delete; AddedByThem gives Delete(ours) and Keep theirs). `ConflictView.test.tsx` — a binary conflict (`text: false`) shows the panel and no CodeMirror pane; clicking a `deletes: true` button calls `confirmAction` first and runs `TakeSide` only when confirmed; a keep button runs `{kind:"TakeSide", path, side}` without confirming.
- [ ] **Step 2: Run** `pnpm test src/conflicts` — expect FAIL.
- [ ] **Step 3: Implement** as specified.
- [ ] **Step 4: Run** `pnpm test && pnpm build` — expect PASS.
- [ ] **Step 5: Commit** `feat(ui): pick-a-side panel for file-level conflicts`.

---

### Task 8: Open the view from the list and the banner

**Files:**
- Modify: `src/App.tsx`, `src/wip/WipPanel.tsx`, `src/banner/OperationBanner.tsx`, and their tests (`src/App.test.tsx`, `src/wip/WipPanel.test.tsx`, `src/banner/OperationBanner.test.tsx`)

**Interfaces:**
- Consumes: Task 4 `conflictFiles`; Task 7 `ConflictView`.
- Produces: App state `conflict: ConflictFile | null` shown in the centre area in place of the graph (like the diff view); closed by `onClose`, cleared on repo change. The conflicted section of the WIP panel opens it on click (non-text kinds open the pick-a-side panel). `OperationBanner` gains `onResolve?: () => void`; when `conflicted > 0` it shows "N conflicted files" and a "Resolve…" button that calls `onResolve`, which opens the first conflicted file from `conflictFiles`. The banner copy "resolve them in your editor or terminal" is removed.
- Conflicted files are listed whether or not an operation is in progress (a stash pop can conflict without one), so the WIP section must not depend on `operation`.

- [ ] **Step 1: Write the failing tests:** `App.test.tsx` — clicking a conflicted WIP row shows `ConflictView` in the centre and hides the graph; closing returns to the graph. `OperationBanner.test.tsx` — with `conflicted: 2` the text reads "2 conflicted files" and "Resolve…" calls `onResolve`; the old "your editor or terminal" copy is gone. `WipPanel.test.tsx` — a conflicted row click calls `onOpen` with the file.
- [ ] **Step 2: Run** `pnpm test` — expect FAIL.
- [ ] **Step 3: Implement.** Keep the existing `diff` state and the perf hook untouched; the conflict view is a separate state.
- [ ] **Step 4: Run** `pnpm test && pnpm build` — expect PASS.
- [ ] **Step 5: Commit** `feat(ui): open the conflict editor from the list and banner`.

---

### Task 9: End-to-end conflicts and owner checklist

**Files:**
- Create: `crates/gitlane-core/tests/conflicts.rs` (if Task 3 did not create it; otherwise extend it)
- Modify: `docs/measurements.md`

- [ ] **Step 1: Write the failing end-to-end tests** through `run_op` only, on throwaway repos:
  `merge_conflict_resolved_then_continued` — `Op::Merge` leaves a conflict; `conflict_files` lists the path as BothModified with `text`; `Op::ResolveFile` with the chosen text; `Op::Continue` finishes the merge (a merge commit exists, no operation in progress).
  `rebase_conflict_resolved_then_continued` — a Gitlane interactive rebase (Task 3 of Phase 3 path: `Op::Rebase`) stops on a conflict; the rebase marker exists; resolve with `TakeSide Theirs`; `Op::Continue` finishes and returns a restore point with label `interactive rebase`.
  `cherry_pick_conflict_take_side_then_continue` — `Op::CherryPick` conflict; `TakeSide Ours`; `Op::Continue`; a commit exists.
  `stash_pop_conflict_without_operation` — `Op::StashPop` with a conflict: no operation is in progress, `conflict_files` lists the path, resolve with `ResolveFile`; `git stash list` still has the entry (pop keeps it on conflict).
  `continue_refused_while_unmerged` — `Op::Continue` during a merge conflict that is not yet resolved returns git's error verbatim (non-empty, contains the word "conflict" or git's "unmerged" text; assert exact text captured from git on this platform).
- [ ] **Step 2: Run** `cargo test --workspace` — expect the new tests to pass or to expose a real bug. Fix any real bug in its owning module with a focused test there.
- [ ] **Step 3: Owner checklist.** Add `## Phase 4 owner checklist` to `docs/measurements.md`, in the style of the Phase 3 section, with unchecked boxes for: a merge conflict resolved in the editor (Take ours/theirs/both, Previous/Next, Mark resolved, Continue from the banner); a rebase conflict from the Gitlane rebase editor; a stash pop conflict (no banner, list still works); a binary conflict (pick side); modified-vs-deleted (Delete asks first); a CRLF file; drag does not matter here. Add the memory step: "With the conflict editor open on a large file, run `pnpm measure` and record the peak; target ≤ 450 MB; back under 300 MB idle within a minute of closing." Note builder call 9.
- [ ] **Step 4: Run** `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings && pnpm test && pnpm build` — expect PASS.
- [ ] **Step 5: Commit** `test: conflicts end to end; Phase 4 owner checklist`.

---

## Phase 4 done when

- Every task is committed; `cargo test --workspace`, clippy, `pnpm test` and `pnpm build` pass.
- `merge_conflict_resolved_then_continued`, `rebase_conflict_resolved_then_continued`, `cherry_pick_conflict_take_side_then_continue` and `stash_pop_conflict_without_operation` pass through `run_op` alone.
- The owner's Phase 4 checklist exists in `docs/measurements.md`, including the memory step, for the owner to run (Claude cannot see the app's screen).
- Backlog still open from Phase 2 and Phase 3 (see `gitlane-phase3-backlog` memory) is carried forward unchanged.

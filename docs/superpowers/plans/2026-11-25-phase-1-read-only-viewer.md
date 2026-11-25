# Phase 1 — Read-only Viewer Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Gitlane replaces GitKraken for *looking*: a fast, GitKraken-style commit
graph of every branch, commit details with diffs, a side panel of branches / tags /
stashes / worktrees with ahead/behind, find by message or SHA, solo/hide, and live
refresh — inside the memory and speed targets, on `~/code/team-repo` and the 100k repo.

**Architecture:** The core crate gains a compact in-memory **commit index** built
with `gix` (all refs, date-ordered), a **lane layout** computed in Rust, and a
**graph view** (solo/hide filter + layout + find) that serves rows by range. Diffs,
ref lists and stashes come from the `git` CLI (read-only) through one unified-diff
parser that Phase 2 reuses for staging. The Tauri crate holds one **repo session**
per open repo (index, view, file watcher) keyed by repo root; the React UI renders
only visible rows (own virtualization, lanes on one canvas) and asks for pages.

**Tech Stack:** Rust (Homebrew rustup), `gix` (latest release), `notify` (FSEvents),
`ignore` (gitignore matching), Tauri 2 + `tauri-plugin-single-instance` +
`tauri-plugin-clipboard-manager`, React 18 + TypeScript + Vite, Vitest + Testing Library.

**Spec:** `docs/superpowers/specs/2026-11-24-git-gui-design.md` (Goals 1, 3, 8, 11–13;
"How it's built"; Phase 1). Phase 0 plan: `docs/superpowers/plans/2026-11-24-phase-0-foundation.md`.

## Global Constraints

- macOS on Apple Silicon only. Names: product `Gitlane`, identifier `dev.gitlane.app`,
  app crate `gitlane` (lib `gitlane_lib`), core crate `gitlane-core` (lib `gitlane_core`).
- **One window, one web view.** Repo tabs are UI tabs.
- `cargo` needs `export PATH="/opt/homebrew/opt/rustup/bin:$PATH"` in every shell.
- Every `git` call goes through `GitRunner` (prompts off, `LC_ALL=en_US.UTF-8`,
  `-c color.ui=false -c core.quotepath=false`). **Phase 1 is read-only:** every
  `git` call uses `Access::Read` (`--no-optional-locks`, `GIT_OPTIONAL_LOCKS=0`), and
  no code path writes to a repository, its index or its config.
- **Two paths to Git (spec "How it's built"):** `gix` for the commit index, refs and
  commit details (in-process, no `git` subprocess in `index.rs`). The `git` CLI for
  diffs, ref lists with ahead/behind, stashes and worktrees. Ruling for this plan:
  committed-history **line diffs come from `git diff-tree`**, not `gix`, so whitespace
  handling, rename detection and binary detection match terminal `git`, and Phase 2's
  working-copy diffs share the same parser.
- **The UI never receives the whole history:** rows are requested by range,
  at most **1000 rows per request**; the UI keeps at most **10 pages of 200 rows**.
- Speed: first graph paint **< 500 ms on `~/code/team-repo`** and **< 1 s on the synthetic
  100k repo** (release build, owner's Mac). Idle memory (only one repo open, settled
  60 s): **≤ 300 MB** and ≤ one third of GitKraken's figure under the same conditions.
- Never freeze the UI: all `git`/`gix` work runs in `spawn_blocking` or a background
  thread, never on the main thread.
- On failure, show `git`'s (or `gix`'s) error text verbatim.
- **Never write to `~/code/team-repo`.** Tests use throwaway repos (`TestRepo`). Opening team-repo
  in the app is allowed because Phase 1 only reads.
- Dark theme, GitKraken-style layout (spec "Layout"). No UI libraries for virtualization,
  menus or diffs: virtualization is our own hook; menus are native Tauri menus
  (`@tauri-apps/api/menu`); CodeMirror is not used in Phase 1.
- UI tests that need a DOM start with `// @vitest-environment jsdom`.

## Review Focus

1. **Ref churn from outside** (a terminal `git fetch` updating hundreds of remote refs,
   a rebase moving HEAD many times in a second) — one rebuild per debounce window, the
   graph keeps its scroll anchor and selection, and rows from an old generation are
   never mixed with new ones (Task 10 `burst_of_ref_changes_coalesces`, Task 6
   `stale_generation_pages_are_dropped`).
2. **Unusual repo shapes** — shallow clone (missing parents), a ref pointing to a
   missing object, a tag pointing to a tree, an empty repo, detached HEAD, a linked
   worktree whose refs live in the common dir — the graph shows what exists and never
   fails the whole load (Task 2 `shallow_clone_loads`, `broken_ref_is_skipped`,
   `tag_to_tree_is_ignored`, `empty_repo_has_no_rows`, `linked_worktree_sees_all_refs`).
3. **Text that isn't clean UTF-8** — commit messages in Latin-1, paths with spaces /
   Unicode / quotes, CRLF and invalid UTF-8 in diff lines — shown lossily, never a panic
   (Task 2 `non_utf8_message_is_lossy`, Task 7 `diff_of_path_with_spaces_and_unicode`,
   `crlf_and_invalid_utf8_lines`).
4. **Huge content** — a commit touching 10,000 files, a one-line 2 MB minified file, a
   6,000-line lockfile change — collapsed or virtualized, UI stays responsive (Task 7
   `single_huge_line_hits_byte_cap`, `big_change_is_too_large_unless_forced`; Task 8
   `file_list_with_10000_files_renders_few_rows`).
5. **Filters that point at nothing** — a soloed or hidden branch deleted later, solo
   leaving no tips — entries are ignored, an empty view shows a message and Clear
   (Task 4 `solo_of_deleted_branch_gives_empty_view`, Task 6 `empty_filter_view_offers_clear`).

---

## File Structure

```
crates/gitlane-core/src/index.rs       CommitIndex: gix walk of all refs, date order, ref labels
crates/gitlane-core/src/layout.rs      lane layout (nodes + segments per row)
crates/gitlane-core/src/view.rs        GraphFilter, GraphView (filter, layout, rows, find)
crates/gitlane-core/src/diff_parse.rs  unified-diff parser (shared with Phase 2)
crates/gitlane-core/src/diff.rs        commit details (gix), commit files + file diff (git CLI)
crates/gitlane-core/src/refs.rs        side panel lists (for-each-ref, stash, worktree)
crates/gitlane-core/src/watch.rs       file watcher: classify, ignore matcher, debounce
crates/gitlane-core/src/external.rs    open-in-editor / reveal-in-Finder argv builders
crates/gitlane-core/src/testutil.rs    + commit_at (explicit dates)
src-tauri/src/state.rs                 + TabCache (cached RepoInfo), path-keyed ops
src-tauri/src/session.rs               RepoSession / Sessions, filter persistence
src-tauri/src/commands.rs              + graph, details, diff, side panel, external commands
src/lib/useVirtualRows.ts              shared virtualization hook (graph, files, diff)
src/graph/{GraphPane,lanes,rowCache,FindBar,RefPill,FilterChip}.tsx|ts
src/details/CommitDetails.tsx, src/details/FileList.tsx
src/diff/{DiffView.tsx,split.ts}
src/sidebar/SidePanel.tsx
src/menu.ts                            native context-menu helper (mockable)
scripts/measure-memory.mjs             + GITLANE_PERF lines
docs/measurements.md                   + Phase 1 results
```

---

### Task 1: App plumbing carried over from Phase 0

The Phase 0 final review deferred these; Phase 1's live refresh and many repo
commands build on them.

**Files:**
- Modify: `src-tauri/src/state.rs`, `src-tauri/src/commands.rs`, `src-tauri/src/lib.rs`,
  `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json`, `src-tauri/capabilities/default.json`,
  `crates/gitlane-core/src/tabs.rs`, `src/api.ts`, `src/App.tsx`, `src/App.test.tsx`,
  `src/components/TabStrip.tsx`, `src/components/TabStrip.test.tsx`

**Interfaces:**
- Consumes: `SavedTabs`, `open_repo`, `RepoInfo`, `restore` (Phase 0).
- Produces:
  - core `SavedTabs::index_of(&self, root: &Path) -> Option<usize>`.
  - `state.rs`: `pub struct TabCache { infos: HashMap<PathBuf, Result<RepoInfo, String>> }` with
    `pub fn view(&mut self, saved: &SavedTabs, open: &dyn Fn(&Path) -> Result<RepoInfo, String>) -> TabsView`
    (calls `open` only for paths not cached), `pub fn insert(&mut self, root: PathBuf, info: RepoInfo)`,
    `pub fn invalidate(&mut self, root: &Path)`. `AppState` holds `cache: Mutex<TabCache>`.
  - Tauri commands keyed by path: `close_tab(path: String)`, `set_active_tab(path: String)`
    (unknown path → no change, returns the current view), plus
    `refresh_tab(path: String) -> TabsView` (invalidates and re-opens that tab's info).
    `get_tabs`, `open_repo_tab(path)` unchanged. `api.ts`: `closeTab(path)`, `setActiveTab(path)`,
    `refreshTab(path)`.
  - Single instance: a second launch with a positional repo path opens/activates that tab in
    the running app, focuses the main window and emits Tauri event `tabs-changed` (no payload);
    `App.tsx` re-runs `getTabs` on it.
  - CSP: `security.csp` =
    `default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src ipc: http://ipc.localhost`;
    `security.devCsp` = the same plus `ws://localhost:1420 http://localhost:1420` in `connect-src`.
  - Logging in every build: `tauri-plugin-log` at `Info` to stdout in debug builds, `Warn` to
    the app log directory in release builds.

- [ ] **Step 1: Write failing Rust tests** in `state.rs`:
  - `view_uses_cached_info`: `TabCache::view` with a counting `open` closure over 2 saved
    paths → 2 calls; a second `view` → still 2 calls; after `invalidate(path0)` → 3 calls.
  - `cached_error_is_kept_until_invalidated`: `open` returns `Err("gone")` → tab error `gone`;
    a second `view` does not call `open` again.
  - In `tabs.rs`: `index_of_finds_root` (present → `Some(i)`, absent → `None`).
- [ ] **Step 2: Write failing UI test** in `TabStrip.test.tsx` / `App.test.tsx`: clicking `×` on
  the second tab calls `onClose` with that tab's **path**; `App` calls `closeTab("/b")` (mocked
  `api`), and on a mocked `tabs-changed` event calls `getTabs` again.
- [ ] **Step 3: Run** `cargo test --workspace && pnpm test` — expect FAIL.
- [ ] **Step 4: Implement.** `view()` in `commands.rs` uses the cache; `open_repo_tab` inserts the
  info it already computed (no second `open_repo`). Add `tauri-plugin-single-instance` (register
  it first, before other plugins, as its docs require) and route its argv through the same
  "ignore `-`-prefixed args" rule as the launch CLI path.
- [ ] **Step 5: Run** `cargo test --workspace && pnpm test && pnpm build` — expect PASS.
- [ ] **Step 6: Manual check.** `pnpm tauri dev`: no CSP errors in the web inspector console;
  with the dev app running, launching the built debug binary with `~/code/team-repo` as argument
  focuses the running window with the team-repo tab active instead of opening a second window.
- [ ] **Step 7: Commit** `feat(app): cached tab info, path-keyed tab commands, single instance, CSP`.

---

### Task 2: Commit index

**Files:**
- Create: `crates/gitlane-core/src/index.rs`
- Modify: `crates/gitlane-core/src/lib.rs`, `crates/gitlane-core/Cargo.toml` (add `gix`,
  latest release, `default-features = false` plus only the features needed),
  `crates/gitlane-core/src/testutil.rs`

**Interfaces:**
- Consumes: `TestRepo` (Phase 0).
- Produces:
  - testutil: `TestRepo::commit_at(&self, msg: &str, files: &[(&str, &str)], unix_time: i64) -> String`
    and `TestRepo::merge_at(&self, name: &str, msg: &str, unix_time: i64) -> String`
    (both set `GIT_AUTHOR_DATE` and `GIT_COMMITTER_DATE` to `"<unix_time> +0000"`).
  - ```rust
    pub type Oid = [u8; 20];
    #[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
    pub enum RefKind { LocalBranch, RemoteBranch, Tag, DetachedHead }
    #[derive(Serialize, Clone, Debug, PartialEq, Eq)]
    pub struct RefLabel { pub full: String, pub name: String, pub kind: RefKind, pub is_head: bool }
    pub enum IndexError { Open(String), Sha256Unsupported, Read(String) }  // Display = message
    pub struct CommitIndex { /* compact columns, see below */ }
    impl CommitIndex {
        pub fn load(repo_path: &Path) -> Result<CommitIndex, IndexError>;
        pub fn len(&self) -> usize;
        pub fn oid(&self, i: u32) -> &Oid;
        pub fn hex(&self, i: u32) -> String;               // 40 lowercase hex
        pub fn parents(&self, i: u32) -> &[u32];           // indices, commit parent order
        pub fn summary(&self, i: u32) -> &str;             // first line of the message
        pub fn author(&self, i: u32) -> &str;              // author name
        pub fn author_time(&self, i: u32) -> i64;          // unix seconds
        pub fn refs(&self, i: u32) -> &[RefLabel];         // labels at this commit
        pub fn ref_tips(&self) -> &[(RefLabel, u32)];      // every label with its commit
        pub fn head(&self) -> Option<u32>;                 // commit HEAD points to
        pub fn position(&self, oid: &Oid) -> Option<u32>;
        pub fn heap_bytes(&self) -> usize;                 // estimate, for the perf test
    }
    ```
  - **Order:** index `i` is the row in the unfiltered graph, in git's `--date-order`
    semantics: no commit before all of its children; otherwise newest **committer** time
    first; ties broken by `Oid` ascending.
  - **Refs included:** `refs/heads/*` (`LocalBranch`, `name` = short name, `is_head` when HEAD
    points to it), `refs/remotes/*` except symbolic `*/HEAD` (`RemoteBranch`, `name` like
    `origin/feature/x`), `refs/tags/*` peeled to a commit (`Tag`; tags that peel to a tree or
    blob are skipped), and HEAD when detached (`DetachedHead`, `full` = `"HEAD"`, `name` = `"HEAD"`).
    Labels at one commit sorted: HEAD branch, other local, remote, tags, each by name.
    Other refs (`refs/stash`, `refs/notes`, …) are not walked.
  - **Robustness:** a ref whose target object is missing is skipped (logged with `log::warn!`);
    parents missing from the object database (shallow clones) are omitted; messages are
    decoded lossily to UTF-8; a SHA-256 repository returns `Sha256Unsupported`
    (message `"SHA-256 repositories aren't supported yet"`).
  - **Compact storage:** `Vec<Oid>`; parents as one `Vec<u32>` plus offsets; author names
    interned (`Vec<String>` + `u32` ids); summaries in one `String` arena plus offsets;
    times as `i64`; labels in a map from commit to `Vec<RefLabel>`; `position` via a sorted
    `Vec<(Oid, u32)>` or a `HashMap`. Use the commit-graph file when present (gix does).

- [ ] **Step 1: Write failing tests** in `index.rs` (all against `TestRepo`):
  - `linear_history_in_date_order`: 3 commits at t=100, 200, 300 → `len() == 3`, row 0 is
    the t=300 commit, `parents(0) == [1]`, `parents(2) == []`, `summary(0)` is its message,
    `author(0) == "Test"` (whatever name `TestRepo` configures).
  - `children_before_parents_even_with_skewed_clock`: child committed at t=100 whose parent
    has t=500 → child's row < parent's row.
  - `merge_order_and_parents`: `A(100)` on main; branch `f`: `F(200)`; main: `B(300)`;
    `merge_at("f", "M", 400)` →
    rows `[M, B, F, A]`, `parents(M) == [row(B), row(F)]`.
  - `labels_for_branches_tags_and_head`: on main's tip: `main` (HEAD), lightweight tag `v1`,
    and `refs/remotes/origin/main` (created with `update-ref`); on `feat`'s tip: annotated tag
    `v2` → labels at main's tip exactly `[main (LocalBranch, is_head), origin/main (RemoteBranch),
    v1 (Tag)]`; at feat's tip `[feat (LocalBranch), v2 (Tag)]` (`v2` peeled to the commit);
    `full` values are `refs/heads/main`, `refs/remotes/origin/main`, `refs/tags/v1`, ….
  - `detached_head_label`: checkout `HEAD~1 --detach` → that commit has a `DetachedHead` label,
    no branch has `is_head`.
  - `empty_repo_has_no_rows`: fresh repo → `len() == 0`, `head() == None`.
  - `shallow_clone_loads`: `git clone --depth 2 file://<repo>` of a 5-commit repo → `len() == 2`,
    last row has no parents.
  - `broken_ref_is_skipped`: write `refs/heads/broken` containing a 40-hex sha that doesn't
    exist → load succeeds, other commits present, no label `broken`.
  - `tag_to_tree_is_ignored`: `git tag treetag HEAD^{tree}` → load succeeds, no `treetag` label.
  - `linked_worktree_sees_all_refs`: `git worktree add ../wt -b wtb` then `load(<wt path>)` →
    labels include `main` and `wtb`; `is_head` is on `wtb`.
  - `non_utf8_message_is_lossy`: commit created with `-c i18n.commitEncoding=ISO-8859-1` and a
    message containing byte `0xE9` (write the message with `git commit -F <file>` from raw bytes)
    → `summary(0)` contains `U+FFFD` or `é`, no panic.
  - `position_and_hex_roundtrip`: for every row `i`, `position(oid(i)) == Some(i)` and
    `hex(i)` matches `git rev-parse`.
  - `#[ignore] perf_synthetic_100k`: loads `~/code/.gitlane-fixtures/synthetic-100k`
    (skip with a message if missing); prints load ms and `heap_bytes()`; asserts
    `len() == 100000` and load < 700 ms in release (`cargo test --release -- --ignored`).
- [ ] **Step 2: Run** `cargo test -p gitlane-core index` — expect FAIL.
- [ ] **Step 3: Implement** `CommitIndex::load`: open with `gix`, collect ref tips, walk all
  commits reachable from them (parents + committer time + author + summary), then order with
  Kahn's algorithm over the child→parent DAG using a max-heap keyed by
  `(committer_time, Reverse(oid))`, then remap parent oids to row indices.
- [ ] **Step 4: Run** `cargo test -p gitlane-core` and the ignored perf test in release — expect
  PASS, record the printed numbers in the report.
- [ ] **Step 5: Commit** `feat(core): compact commit index with gix`.

---

### Task 3: Lane layout

**Files:**
- Create: `crates/gitlane-core/src/layout.rs`
- Modify: `crates/gitlane-core/src/lib.rs`

**Interfaces:**
- Consumes: nothing from earlier tasks (pure; rows are `usize`).
- Produces:
  ```rust
  #[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
  pub enum SegKind { Pass, ToNode, FromNode }
  #[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
  pub struct Segment { pub kind: SegKind, pub lane: u16, pub color: u16 }
  pub struct Layout { /* nodes: Vec<(u16,u16)>, seg offsets: Vec<u32>, segs: Vec<Segment>, width */ }
  impl Layout {
      /// `parents_of(row, out)` pushes the parent ROWS of `row` in commit parent order.
      /// Precondition: every parent row > row. Parents outside the view are not pushed.
      pub fn compute(n: usize, parents_of: &mut dyn FnMut(usize, &mut Vec<usize>)) -> Layout;
      pub fn node(&self, row: usize) -> (u16, u16);   // (lane, color)
      pub fn segments(&self, row: usize) -> &[Segment];
      pub fn width(&self) -> u16;                      // max lanes in use at any row
  }
  ```
  Drawing meaning (per row strip, node at the strip's centre): `Pass` = vertical line through
  the whole strip at `lane`; `ToNode` = line from the top of the strip at `lane` to the node;
  `FromNode` = line from the node to the bottom of the strip at `lane`.

- [ ] **Step 1: Write failing tests** with this exact algorithm as the reference:
  ```
  lanes: Vec<Option<(expected_row, color)>>, next_color = 0
  for row r:
    hits = lanes whose expected_row == r
    if hits empty: lane = first None slot (else push); color = next_color++
    else:          lane = min(hits);                 color = its color
    segments, in this order:
      Pass{L, colorL}   for every other occupied lane L (ascending L)
      ToNode{L, colorL} for every L in hits (ascending L)
    clear every lane in hits
    for parents p0..pk:
      p0: lanes[lane] = (p0, color); FromNode{lane, color}
      pj (j ≥ 1): if some lane L already expects pj → FromNode{L, colorL}
                  else L = first None slot (else push); c = next_color++;
                       lanes[L] = (pj, c); FromNode{L, c}
    width = max(width, number of slots up to the last occupied one, and lane + 1)
  ```
  - `linear`: 3 rows, parents `0→1→2` → nodes all `(0,0)`; segments row0 `[FromNode{0,0}]`,
    row1 `[ToNode{0,0}, FromNode{0,0}]`, row2 `[ToNode{0,0}]`; `width() == 1`.
  - `branch_and_merge`: parents `0→[2,1]`, `1→[3]`, `2→[3]`, `3→[]` →
    row0 node `(0,0)`, `[FromNode{0,0}, FromNode{1,1}]`;
    row1 node `(1,1)`, `[Pass{0,0}, ToNode{1,1}, FromNode{1,1}]`;
    row2 node `(0,0)`, `[Pass{1,1}, ToNode{0,0}, FromNode{0,0}]`;
    row3 node `(0,0)`, `[ToNode{0,0}, ToNode{1,1}]`; `width() == 2`.
  - `freed_slot_is_reused`: two unrelated roots, rows `0→[]`, `1→[]` → both nodes in lane 0,
    colors 0 and 1, `width() == 1`.
  - `merge_into_existing_lane`: parents `0→[2]`, `1→[3,2]`, `2→[3]`, `3→[]` → row1 node `(1,1)`
    with `[Pass{0,0}, FromNode{1,1}, FromNode{0,0}]` (second parent joins the lane already
    expecting row 2, no new colour); row2 `[Pass{1,1}, ToNode{0,0}, FromNode{0,0}]`;
    row3 `[ToNode{0,0}, ToNode{1,1}]`; colour 2 never appears; `width() == 2`.
  - `continuity_property`: for 50 random DAGs (in-file xorshift PRNG, 200 rows, 0–3 parents
    each, parents > row) → for every row r < n-1, the set of lanes leaving the bottom of r
    (`Pass` ∪ `FromNode`) equals the set entering the top of r+1 (`Pass` ∪ `ToNode`); every
    lane < `width()`.
  - `#[ignore] perf_100k_rows`: random DAG of 100,000 rows, ≤ 2 parents → compute < 150 ms in
    release; print the time and `segs.len()`.
- [ ] **Step 2: Run** `cargo test -p gitlane-core layout` — expect FAIL.
- [ ] **Step 3: Implement** `Layout::compute` (the reference algorithm, compact storage).
- [ ] **Step 4: Run** `cargo test -p gitlane-core layout` (+ ignored perf test in release) — PASS.
- [ ] **Step 5: Commit** `feat(core): lane layout`.

---

### Task 4: Graph view — solo/hide filter, rows, find

**Files:**
- Create: `crates/gitlane-core/src/view.rs`
- Modify: `crates/gitlane-core/src/lib.rs`

**Interfaces:**
- Consumes: `CommitIndex`, `RefLabel` (Task 2), `Layout`, `Segment` (Task 3).
- Produces:
  ```rust
  #[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
  pub struct GraphFilter { pub solo: Vec<String>, pub hidden: Vec<String> }   // RefLabel.full values
  #[derive(Serialize, Clone, Debug, PartialEq)]
  pub struct GraphRow {
      pub row: u32, pub sha: String, pub summary: String, pub author: String, pub time: i64,
      pub refs: Vec<RefLabel>, pub is_head: bool, pub lane: u16, pub color: u16,
      pub segments: Vec<Segment>,
  }
  pub struct GraphView { /* rows: Vec<u32> commit ids, row_of: commit → row, layout, filter */ }
  impl GraphView {
      pub fn build(index: &CommitIndex, filter: &GraphFilter) -> GraphView;
      pub fn len(&self) -> usize;
      pub fn width(&self) -> u16;
      pub fn rows(&self, index: &CommitIndex, start: usize, count: usize) -> Vec<GraphRow>;  // count capped at 1000
      pub fn row_of_commit(&self, commit: u32) -> Option<usize>;
      pub fn find(&self, index: &CommitIndex, query: &str) -> Vec<u32>;  // matching rows, ascending
  }
  ```
  - **Filter:** tips = labels in `ref_tips()` whose `full` is in `solo` (when `solo` is
    non-empty) else every label; minus labels whose `full` is in `hidden`. Names not present
    in the index are ignored. Visible commits = reachable from the tips. Rows keep index
    order. Parents outside the view are dropped before layout.
  - **Labels in rows:** a label is shown if its commit is visible and it is not hidden.
  - **Find:** query trimmed; empty → `[]`. A row matches if its summary contains the query
    case-insensitively (Unicode lowercase), or the query is 4–40 hex digits and the sha starts
    with it (lowercased). Only the current view is searched.

- [ ] **Step 1: Write failing tests** (build `CommitIndex` from `TestRepo`):
  - `unfiltered_view_matches_index`: `len() == index.len()`, `rows(0, 2)` has rows 0 and 1 with
    the index's sha/summary/author/time, labels and the layout's lane/segments.
  - `rows_range_is_clamped`: `rows(len-1, 50)` → 1 row; `rows(len+5, 10)` → empty;
    `rows(0, 5000)` → at most 1000.
  - `solo_shows_only_reachable_commits`: main `A←B`, branch `f` from A with `F1←F2`;
    solo `refs/heads/f` → rows are `F2, F1, A` (no B), no `main` label.
  - `hide_drops_only_exclusive_commits`: same repo, hidden `refs/heads/f` → `B, A` remain,
    `F1/F2` gone; hiding `main` while `f` visible keeps `A` (shared).
  - `solo_of_deleted_branch_gives_empty_view`: solo `["refs/heads/gone"]` → `len() == 0`.
  - `find_by_message_case_insensitive`: summaries `"Fix login"`, `"add LOGIN test"`, `"other"`
    → `find("login")` returns both rows ascending; `find("  ")` → `[]`.
  - `find_by_sha_prefix`: `find(&sha[..7])` → that row; `find(&sha[..3])` → only message
    matches (3 chars is not a sha prefix); uppercase prefix works.
  - `find_ignores_hidden_commits`: hidden branch's commit message not found.
  - `row_of_commit_respects_filter`: hidden commit → `None`.
- [ ] **Step 2: Run** `cargo test -p gitlane-core view` — expect FAIL.
- [ ] **Step 3: Implement** `view.rs`.
- [ ] **Step 4: Run** `cargo test -p gitlane-core` — expect PASS.
- [ ] **Step 5: Commit** `feat(core): graph view with solo/hide and find`.

---

### Task 5: Repo sessions and graph commands

**Files:**
- Create: `src-tauri/src/session.rs`
- Modify: `src-tauri/src/commands.rs`, `src-tauri/src/lib.rs`, `src/api.ts`, `src/types.ts`

**Interfaces:**
- Consumes: `CommitIndex`, `GraphView`, `GraphFilter`, `GraphRow` (Tasks 2–4); `AppState`,
  `RUNNER`, `TabCache` (Task 1).
- Produces:
  - ```rust
    pub struct GraphState { pub index: CommitIndex, pub view: GraphView, pub generation: u64 }
    pub struct RepoSession { pub root: PathBuf, pub graph: RwLock<Arc<GraphState>> }
    #[derive(Serialize, Clone, Debug)]
    pub struct RepoChangedEvent { pub root: PathBuf, pub generation: u64, pub refs: bool, pub worktree: bool }
    pub struct Sessions { /* Mutex<HashMap<PathBuf, Arc<RepoSession>>>, filters file, on_event */ }
    impl Sessions {
        /// `on_event` is how sessions notify the app (Task 10 emits it as a Tauri event);
        /// Task 5 passes a callback that emits `repo-changed` but nothing calls it yet.
        pub fn new(filters_file: PathBuf, on_event: Arc<dyn Fn(RepoChangedEvent) + Send + Sync>) -> Sessions;
        pub fn get_or_open(&self, root: &Path) -> Result<Arc<RepoSession>, String>; // builds once per root, even under concurrent calls
        pub fn close(&self, root: &Path);
        pub fn set_filter(&self, root: &Path, filter: GraphFilter) -> Result<Arc<GraphState>, String>; // rebuilds view, generation+1, persists
        pub fn rebuild(&self, root: &Path) -> Result<Arc<GraphState>, String>; // reloads index (Task 10), same filter, generation+1
    }
    ```
  - Filters persist in `<data_dir>/view-state.json`: `{ "<root>": { "solo": [...], "hidden": [...] } }`,
    written with temp file + rename; missing/corrupt → empty filters.
  - DTOs: `GraphSummary { generation: u64, len: u32, width: u16, filter: GraphFilter }`,
    `RowsPage { generation: u64, start: u32, rows: Vec<GraphRow> }`,
    `FindResult { generation: u64, rows: Vec<u32> }`.
  - Commands (all `async` + `spawn_blocking`, `root` is the tab's repo root string):
    `graph_open(root) -> GraphSummary`, `graph_rows(root, start, count) -> RowsPage`,
    `graph_find(root, query) -> FindResult`, `graph_set_filter(root, filter) -> GraphSummary`,
    `graph_row_of(root, sha) -> Option<u32>` (sha = full or ≥ 4-char prefix of a commit in
    the view), `report_perf(name: String, ms: f64)` which prints
    `GITLANE_PERF <name>=<ms rounded to 1 decimal>` to stdout. `close_tab` also closes the session.
  - `api.ts`/`types.ts`: `graphOpen`, `graphRows`, `graphFind`, `graphSetFilter`, `graphRowOf`,
    `reportPerf`, and TS mirrors of `GraphSummary`, `RowsPage`, `FindResult`, `GraphRow`,
    `Segment`, `RefLabel`, `GraphFilter`.

- [ ] **Step 1: Write failing tests** in `session.rs` (plain functions, real `TestRepo`):
  - `open_builds_once_and_is_shared`: two threads call `get_or_open` together → same `Arc`
    (`Arc::ptr_eq`), and a `#[cfg(test)]` `AtomicUsize` build counter on `Sessions` reads 1.
  - `set_filter_bumps_generation_and_persists`: generation 0 → 1; a new `Sessions` on the same
    file applies the saved filter at open.
  - `corrupt_filters_file_is_ignored`: file `{oops` → opens with an empty filter.
  - `close_drops_session`: `close` then `get_or_open` builds again.
  - `open_of_non_repo_fails_with_message`: plain dir → `Err` with the index error message.
- [ ] **Step 2: Run** `cargo test -p gitlane` — expect FAIL.
- [ ] **Step 3: Implement** `session.rs` and the commands; register them in `lib.rs`.
- [ ] **Step 4: Run** `cargo test --workspace && pnpm build` — expect PASS.
- [ ] **Step 5: Commit** `feat(app): repo sessions and graph commands`.

---

### Task 6: Graph UI

**Files:**
- Create: `src/lib/useVirtualRows.ts`, `src/graph/GraphPane.tsx`, `src/graph/lanes.ts`,
  `src/graph/rowCache.ts`, `src/graph/FindBar.tsx`, `src/graph/RefPill.tsx`,
  `src/graph/FilterChip.tsx`, `src/menu.ts`, tests `src/graph/*.test.ts(x)`, `src/lib/useVirtualRows.test.tsx`
- Modify: `src/App.tsx`, `src/App.css`, `src-tauri/Cargo.toml`, `src-tauri/src/lib.rs`,
  `src-tauri/capabilities/default.json`, `package.json` (add `@tauri-apps/plugin-clipboard-manager`,
  `tauri-plugin-clipboard-manager`; capability `clipboard-manager:allow-write-text`, `core:menu:default`)

**Interfaces:**
- Consumes: graph commands and types (Task 5); `RepoPlaceholder` is replaced by the repo layout.
- Produces:
  - `useVirtualRows({ count, rowHeight, overscan, scrollRef }) -> { first: number, last: number, totalHeight: number }` —
    renders only rows in `[first, last]`; used by graph, file list and diff.
  - `class RowCache { constructor(pageSize = 200, maxPages = 10); get(row): GraphRow | undefined; put(page: RowsPage): void; missingPages(first, last): number[]; reset(generation): void }`
    — LRU eviction beyond `maxPages`; `put` ignores pages whose `generation` differs from the current one.
  - `drawLanes(ctx, rows: GraphRow[], opts: { firstRowTop: number, rowHeight: 24, laneWidth: 12, palette: string[] })`
    and the pure geometry `segmentLine(seg, nodeLane, rowTop, rowHeight, laneWidth) -> { x1, y1, x2, y2 }`
    (x of lane L = `L * laneWidth + laneWidth / 2`; node at the row's vertical centre).
  - `showContextMenu(items: { label: string; action: () => void; enabled?: boolean }[])` in
    `src/menu.ts` (native menu via `@tauri-apps/api/menu`; mocked in tests).
  - `<GraphPane root onSelect(sha) selectedSha />` — calls `graphOpen(root)` when mounted or
    when `root` changes, then pages rows with `graphRows`. Layout values:
    row height **24 px**, lane width **12 px**, node radius **4 px** (HEAD commit: ring);
    columns `refs (180 px) | graph (clamp(width×12+12, 48, 480) px, overflow clipped) |
    summary (flex) | author (140 px) | date (130 px, local "YYYY-MM-DD HH:mm") | sha (7 chars, 70 px)`;
    8-colour lane palette, `color % 8`; lanes drawn on **one canvas** the size of the viewport,
    redrawn on scroll in `requestAnimationFrame`.
  - Ref pills: local branch, remote branch, tag, `HEAD` styled differently; HEAD branch bold;
    more than 2 labels on a row → first 2 + `+N` with the rest in the `title`.
  - Selection: click selects; ↑/↓ move the selection and scroll it into view; right-click a
    row → menu `Copy commit SHA` (clipboard plugin `writeText`).
  - Find bar: ⌘F opens it with focus; typing (debounced 150 ms) calls `graphFind`; shows
    `k of n` or `No matches`; Enter = next, ⇧Enter = previous (wrapping), jumping scrolls the
    match into view and selects it; matching rows get a highlight; Esc closes it.
  - Filter chip above the graph when a filter is active: `Solo: <names>` / `Hidden: N` with a
    `Clear` button → `graphSetFilter(root, { solo: [], hidden: [] })`. An empty view shows
    `No commits match the current filter` with the same `Clear` button. An empty repo shows
    `No commits yet`.
  - Perf: after the first frame that paints rows following `graphOpen`, call
    `reportPerf("first_paint", ms since the graphOpen call started)` once per open.
  - The app body becomes `side panel (Task 9) | GraphPane | details panel (Task 8)`; until
    those tasks land, the side and details columns are empty placeholders.

- [ ] **Step 1: Write failing tests:**
  - `rowCache.test.ts`: `missingPages(150, 450)` → `[0, 1, 2]` when empty; after `put` of page 1
    → `[0, 2]`; 11 puts evict the least recently used; `stale_generation_pages_are_dropped`:
    `reset(2)` then `put({generation: 1, …})` → `get` returns `undefined`.
  - `lanes.test.ts`: `segmentLine({kind:"Pass",lane:2}, 0, 48, 24, 12)` →
    `{x1:30,y1:48,x2:30,y2:72}`; `ToNode{lane:1}` with node lane 0 → `{x1:18,y1:48,x2:6,y2:60}`;
    `FromNode{lane:3}` with node lane 0 → `{x1:6,y1:60,x2:42,y2:72}`.
  - `GraphPane.test.tsx` (mocked `api`): `graphOpen` returns `len: 100000` → fewer than 100 row elements in
    the DOM; clicking a row calls `onSelect(sha)`; ↓ selects the next row; ⌘F + typing `fix`
    calls `graphFind(root, "fix")`, shows `1 of 3`, Enter → `2 of 3` and that row is selected;
    `empty_filter_view_offers_clear`: `graphOpen` returns `len: 0` and a non-empty filter → shows the
    message and Clear calls `graphSetFilter` with empty lists.
- [ ] **Step 2: Run** `pnpm test` — expect FAIL.
- [ ] **Step 3: Implement** the hook, cache, canvas drawing, pane, find bar, pills, chip, menu helper.
- [ ] **Step 4: Run** `pnpm test && pnpm build` — expect PASS.
- [ ] **Step 5: Manual check.** `pnpm tauri dev` with `~/code/team-repo` and with the synthetic 100k
  repo: scrolling is smooth to the bottom, lanes join correctly at merges, ⌘F finds a known
  message, the terminal shows a `GITLANE_PERF first_paint=` line.
- [ ] **Step 6: Commit** `feat(ui): virtualized commit graph with canvas lanes and find`.

---

### Task 7: Commit details and diffs (core)

**Files:**
- Create: `crates/gitlane-core/src/diff_parse.rs`, `crates/gitlane-core/src/diff.rs`
- Modify: `crates/gitlane-core/src/lib.rs`

**Interfaces:**
- Consumes: `GitRunner`, `Access::Read` (Phase 0), `TestRepo::commit_at` (Task 2).
- Produces:
  - `diff_parse.rs`:
    ```rust
    #[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)] pub enum LineKind { Context, Add, Del }
    #[derive(Serialize, Clone, Debug, PartialEq)]
    pub struct DiffLine { pub kind: LineKind, pub old_no: Option<u32>, pub new_no: Option<u32>, pub text: String, pub no_eol: bool }
    #[derive(Serialize, Clone, Debug, PartialEq)]
    pub struct Hunk { pub header: String, pub old_start: u32, pub old_lines: u32, pub new_start: u32, pub new_lines: u32, pub lines: Vec<DiffLine> }
    #[derive(Clone, Debug, PartialEq)]
    pub struct ParsedFile { pub old_path: Option<String>, pub new_path: Option<String>, pub binary: bool, pub hunks: Vec<Hunk> }
    pub fn parse_patch(bytes: &[u8]) -> Vec<ParsedFile>;
    ```
    `text` is the line without its `+`/`-`/` ` prefix and trailing `\n`, lossy UTF-8 (a `\r`
    is kept); `\ No newline at end of file` sets `no_eol` on the line before it; hunk counts
    default to 1 when omitted (`@@ -1 +1 @@`); `/dev/null` sides become `None`.
  - `diff.rs`:
    ```rust
    #[derive(Serialize)] pub struct Person { pub name: String, pub email: String, pub time: i64 }
    #[derive(Serialize)] pub struct CommitDetails { pub sha: String, pub parents: Vec<String>, pub author: Person, pub committer: Person, pub message: String }
    #[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)] pub enum FileStatus { Added, Modified, Deleted, Renamed, Copied, TypeChanged }
    #[derive(Serialize, Clone, Debug, PartialEq)] pub struct FileChange { pub path: String, pub old_path: Option<String>, pub status: FileStatus, pub additions: u32, pub deletions: u32, pub binary: bool }
    #[derive(Serialize, Clone, Copy, Default)] pub struct DiffOptions { pub ignore_whitespace: bool, pub force: bool }
    #[derive(Serialize)] pub struct FileDiff { pub path: String, pub old_path: Option<String>, pub binary: bool, pub too_large: Option<TooLarge>, pub hunks: Vec<Hunk> }
    #[derive(Serialize)] pub struct TooLarge { pub lines: u32, pub bytes: u64 }
    pub const HUGE_DIFF_LINES: u32 = 5000;      // additions + deletions
    pub const HUGE_DIFF_BYTES: u64 = 1 << 20;   // patch text, 1 MiB
    pub fn commit_details(root: &Path, sha: &str) -> Result<CommitDetails, String>;   // gix
    pub fn commit_files(runner: &GitRunner, root: &Path, sha: &str, parent: Option<u32>) -> Result<Vec<FileChange>, GitError>;
    pub fn file_diff(runner: &GitRunner, root: &Path, sha: &str, parent: Option<u32>, path: &str, old_path: Option<&str>, opts: DiffOptions) -> Result<FileDiff, GitError>;
    ```
  - `parent`: `None` = first parent (the spec's merge rule); `Some(n)` = n-th parent, 1-based.
    A root commit diffs against the empty tree (`diff-tree --root`).
  - Commands to use: `git diff-tree -r -M -z --no-commit-id --no-ext-diff` with `--raw` /
    `--numstat` for the file list (one or two calls, joined by path); binary files show as
    `-\t-` in numstat. `file_diff` first reads the numstat for that path; if
    `additions + deletions > HUGE_DIFF_LINES` and not `force` → `too_large` with no hunks;
    otherwise runs `git diff-tree -p -M -U3 --no-ext-diff [-w] <parent> <sha> -- <old> <new>`;
    patch output over `HUGE_DIFF_BYTES` without `force` → `too_large` (no hunks).
  - SHAs from the UI are validated as 4–40 hex chars before reaching `git`
    (`Err` otherwise); paths always follow `--`.

- [ ] **Step 1: Write failing parser tests** in `diff_parse.rs`: a two-hunk modify patch (exact
  line numbers on both sides), `@@ -1 +1 @@ fn x` (counts 1, header text kept), an added file
  (`old_path == None`), a deleted file, a rename with no content change, `Binary files a/x and b/x differ`
  → `binary: true`, a `\ No newline at end of file` on the last deleted and added lines.
- [ ] **Step 2: Write failing `diff.rs` tests** against `TestRepo`:
  - `details_of_commit`: author/committer names, emails, times from `commit_at`, full message
    with body, parents' shas.
  - `files_modify_add_delete_rename`: one commit that edits `a.txt`, adds `b.txt`, deletes
    `c.txt`, renames `d.txt` → `e/d2.txt` (same content) → 4 entries with the right status,
    `old_path` on the rename, line counts.
  - `merge_defaults_to_first_parent`: merge of `f` (which added `f.txt`) into main (which
    added `m.txt`) → default files `[f.txt]`; `parent: Some(2)` → `[m.txt]`.
  - `root_commit_lists_all_files`.
  - `ignore_whitespace_hides_whitespace_only_change`: change only indentation → hunks
    non-empty normally, empty with `ignore_whitespace`.
  - `big_change_is_too_large_unless_forced`: 6,000-line file added → `too_large.lines == 6000`,
    no hunks; with `force` → hunks with 6,000 `Add` lines.
  - `single_huge_line_hits_byte_cap`: one-line file of 2 MiB → `too_large` by bytes.
  - `binary_file_is_flagged`: file containing a NUL byte → `binary: true`, no hunks.
  - `diff_of_path_with_spaces_and_unicode`: path `dir with space/Ức "q".txt` → listed with the
    exact path and diffable.
  - `crlf_and_invalid_utf8_lines`: content `a\r\n` and byte `0xFF` → lines contain `\r` /
    `U+FFFD`, no panic.
  - `bad_sha_is_rejected`: `"HEAD; rm"` → `Err` without running git.
- [ ] **Step 3: Run** `cargo test -p gitlane-core diff` — expect FAIL.
- [ ] **Step 4: Implement** both files.
- [ ] **Step 5: Run** `cargo test -p gitlane-core` — expect PASS.
- [ ] **Step 6: Commit** `feat(core): commit details, file lists and diffs`.

---

### Task 8: Details panel, diff view, open in editor / reveal in Finder

**Files:**
- Create: `crates/gitlane-core/src/external.rs`, `src/details/CommitDetails.tsx`,
  `src/details/FileList.tsx`, `src/diff/DiffView.tsx`, `src/diff/split.ts`, tests beside them
- Modify: `crates/gitlane-core/src/lib.rs`, `src-tauri/src/commands.rs`, `src-tauri/src/lib.rs`,
  `src/api.ts`, `src/types.ts`, `src/App.tsx`, `src/App.css`, `src/components/TabStrip.tsx`

**Interfaces:**
- Consumes: `commit_details`, `commit_files`, `file_diff`, DTOs (Task 7); `GraphPane`
  selection, `showContextMenu`, `useVirtualRows` (Task 6); `Env` (Phase 0).
- Produces:
  - `external.rs`: `pub fn editor_argv(env: &Env, target: &Path) -> Vec<String>` — `$GITLANE_EDITOR`
    from `env` if set (program, then `target`), else `code` found on `env["PATH"]`
    (`[<code path>, target]`), else `["open", "-t", target]` for files and `["open", target]` for
    directories; `pub fn reveal_argv(target: &Path) -> Vec<String>` = `["open", "-R", target]`;
    `pub fn spawn_detached(argv: &[String], env: &Env) -> std::io::Result<()>` (stdin/stdout/stderr null).
  - Commands: `commit_details(root, sha)`, `commit_files(root, sha, parent: Option<u32>)`,
    `file_diff(root, sha, parent, path, old_path, ignore_whitespace, force)`,
    `open_in_editor(path)`, `reveal_in_finder(path)` (paths are absolute; a missing path →
    `Err("File not found: <path>")`).
  - `split.ts`: `toSplitRows(hunks: Hunk[]) -> SplitRow[]` with
    `type SplitRow = { kind: "hunk", header: string } | { left: DiffLine | null, right: DiffLine | null }`:
    context lines go on both sides; inside a hunk each run of `Del` lines followed by a run of
    `Add` lines is paired line by line, the shorter side padded with `null`.
  - `<CommitDetails root sha onOpenFile(file, parent) onJump(sha) />`: summary (bold) and body
    (pre-wrap), author name/email and local date-time, committer if different, full SHA with a
    copy button, parents as short-SHA links (`onJump`), and for merges a parent picker
    `Changes vs: parent 1 <short> | parent 2 <short>` (default parent 1), then `<FileList>`.
  - `<FileList files onOpen onContext />`: status letter (A/M/D/R/C/T, coloured), path (rename:
    `old → new`), `+a −d` or `binary`; virtualized with `useVirtualRows` (row height 22 px).
    Right-click a file → `Open in editor`, `Reveal in Finder`, `Copy path` (working-copy path
    `root/path`).
  - `<DiffView root sha parent file onClose />` in the centre area, replacing the graph:
    toolbar with the path, `Unified | Split` toggle, `Ignore whitespace` checkbox, close `×`;
    lines virtualized (row height 18 px, monospace), two line-number gutters in unified mode;
    `too_large` → `Large diff (N lines) not shown` + `Load anyway` (re-requests with
    `force: true`); `binary` → `Binary file not shown`. Esc closes the diff (if the find bar
    is open and focused, Esc closes that first). Mode and whitespace toggles remembered in
    `localStorage` (wrapped in try/catch).
  - Tab right-click menu: `Open in editor`, `Reveal in Finder`, `Close tab`.

- [ ] **Step 1: Write failing tests:**
  - Rust `external.rs`: `editor_prefers_env_override`, `editor_uses_code_on_path` (temp dir with
    an executable `code` stub on `PATH`), `editor_falls_back_to_open_t_for_files_and_open_for_dirs`,
    `reveal_uses_open_r`.
  - `split.test.ts`: hunk `[ctx, del, del, add, ctx]` → rows `[hunk, (ctx,ctx), (del,add), (del,null), (ctx,ctx)]`.
  - `CommitDetails.test.tsx` (mocked api): renders summary, body, author; a merge shows the parent
    picker and choosing parent 2 calls `commitFiles(root, sha, 2)`; clicking a file calls `onOpenFile`.
  - `FileList.test.tsx`: `file_list_with_10000_files_renders_few_rows` (< 200 row elements).
  - `DiffView.test.tsx`: `too_large` shows `Load anyway`, clicking it calls `fileDiff` with
    `force: true`; switching to Split renders two columns; Esc calls `onClose`.
- [ ] **Step 2: Run** `cargo test --workspace && pnpm test` — expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test --workspace && pnpm test && pnpm build` — expect PASS.
- [ ] **Step 5: Manual check** on team-repo: select a merge commit → files vs parent 1; switch to
  parent 2; open `package-lock.json` from a commit that changes it heavily → `Load anyway`
  appears and works; Esc returns to the graph at the same scroll position.
- [ ] **Step 6: Commit** `feat(ui): commit details and diff view`.

---

### Task 9: Side panel

**Files:**
- Create: `crates/gitlane-core/src/refs.rs`, `src/sidebar/SidePanel.tsx`, `src/sidebar/SidePanel.test.tsx`
- Modify: `crates/gitlane-core/src/lib.rs`, `src-tauri/src/commands.rs`, `src-tauri/src/lib.rs`,
  `src/api.ts`, `src/types.ts`, `src/App.tsx`, `src/App.css`

**Interfaces:**
- Consumes: `GitRunner` (Phase 0); `graph_row_of`, `graph_set_filter`, `GraphFilter`,
  `openRepoTab` (Tasks 1, 5); `GraphPane` jump/select and `CommitDetails` (Tasks 6, 8).
- Produces:
  - ```rust
    #[derive(Serialize)] pub struct LocalBranch { pub name: String, pub full: String, pub sha: String, pub upstream: Option<String>, pub ahead: u32, pub behind: u32, pub gone: bool, pub is_head: bool }
    #[derive(Serialize)] pub struct RemoteBranch { pub name: String, pub full: String, pub remote: String, pub sha: String }
    #[derive(Serialize)] pub struct TagRef { pub name: String, pub full: String, pub sha: String }      // peeled commit
    #[derive(Serialize)] pub struct StashEntry { pub index: u32, pub name: String, pub sha: String, pub message: String }
    #[derive(Serialize)] pub struct Worktree { pub path: String, pub branch: Option<String>, pub sha: Option<String>, pub is_current: bool, pub locked: bool, pub prunable: bool }
    #[derive(Serialize)] pub struct SidePanelData { pub local: Vec<LocalBranch>, pub remote: Vec<RemoteBranch>, pub tags: Vec<TagRef>, pub stashes: Vec<StashEntry>, pub worktrees: Vec<Worktree> }
    pub fn side_panel(runner: &GitRunner, root: &Path) -> Result<SidePanelData, GitError>;
    pub fn parse_track(s: &str) -> (u32, u32, bool);   // "ahead 3, behind 2" → (3,2,false); "gone" → (0,0,true); "" → (0,0,false)
    ```
  - Sources: `git for-each-ref` over `refs/heads refs/remotes refs/tags` with a `%00`-separated
    format including `%(refname)`, `%(refname:short)`, `%(objectname)`, `%(*objectname)`,
    `%(upstream:short)`, `%(upstream:track,nobracket)`, `%(HEAD)`; remote `*/HEAD` skipped;
    branches sorted by name, tags by `-creatordate`. Stashes: `git stash list` with a
    `%gd%x00%H%x00%gs%x1e` format (no `refs/stash` → empty). Worktrees:
    `git worktree list --porcelain -z`.
  - Command `side_panel(root) -> SidePanelData`.
  - `<SidePanel root data filter onJump(sha) onShowCommit(sha) onSetFilter(filter) onOpenRepo(path) />`
    (width 240 px): filter input at the top (case-insensitive substring over every section);
    collapsible sections `Local (n)`, `Remote (n)`, `Tags (n)`, `Stashes (n)`, `Worktrees (n)`;
    local rows show `↑a ↓b` when non-zero and `gone` when the upstream is gone; the HEAD branch
    bold with a check mark; branch and tag rows have hover buttons **Solo** and **Hide** (toggle
    membership in `filter.solo` / `filter.hidden` and call `onSetFilter`); hidden refs are dimmed.
    Click a branch or tag → `onJump(sha)`; if `graph_row_of` returns null the app shows a toast
    `Commit is hidden by the current filter`. Click a stash → `onShowCommit(sha)` (details panel
    for the stash commit). Double-click a worktree → `onOpenRepo(path)` (opens it as a tab).

- [ ] **Step 1: Write failing Rust tests** in `refs.rs`:
  - `parse_track_cases`: `"ahead 3, behind 2"`, `"ahead 1"`, `"behind 4"`, `"gone"`, `""`.
  - `local_branches_with_ahead_behind`: `feature` with upstream `main` (`git branch -u main feature`),
    2 commits ahead and 1 behind → `upstream == Some("main")`, `(ahead, behind) == (2, 1)`;
    `is_head` on the checked-out branch.
  - `gone_upstream`: upstream set via config to `refs/remotes/origin/missing` → `gone: true`.
  - `remote_branches_skip_head`: `refs/remotes/origin/main` + symbolic `refs/remotes/origin/HEAD`
    → one remote branch `origin/main`, `remote == "origin"`.
  - `annotated_tag_is_peeled`: `sha` equals the tagged commit.
  - `stashes_listed_newest_first`: two stashes → `stash@{0}` newest, messages kept; repo with no
    stash → empty.
  - `worktrees_listed`: `git worktree add ../wt -b wtb` → 2 worktrees, `is_current` on the main
    one, `branch == Some("wtb")` on the other.
  - `names_with_slashes_and_unicode`: branch `feature/Ức-1` listed exactly.
- [ ] **Step 2: Write failing UI test** `SidePanel.test.tsx`: sections show counts; typing `feat`
  filters to matching rows; clicking **Solo** on `main` calls `onSetFilter({solo:["refs/heads/main"], hidden:[]})`;
  clicking a branch calls `onJump(sha)`; double-clicking a worktree calls `onOpenRepo(path)`.
- [ ] **Step 3: Run** `cargo test --workspace && pnpm test` — expect FAIL.
- [ ] **Step 4: Implement**, wiring `onJump` to `graphRowOf` + scroll/select in `GraphPane`.
- [ ] **Step 5: Run** `cargo test --workspace && pnpm test && pnpm build` — expect PASS.
- [ ] **Step 6: Manual check** on team-repo: 547 remote branches listed; filter narrows them; Solo on
  one branch shows only its commits; Clear restores the graph.
- [ ] **Step 7: Commit** `feat: side panel with branches, tags, stashes, worktrees`.

---

### Task 10: Live refresh

**Files:**
- Create: `crates/gitlane-core/src/watch.rs`
- Modify: `crates/gitlane-core/Cargo.toml` (`notify` with the macOS FSEvents backend, `ignore`),
  `crates/gitlane-core/src/lib.rs`, `src-tauri/src/session.rs`, `src-tauri/src/commands.rs`,
  `src/App.tsx`, `src/graph/GraphPane.tsx`, tests

**Interfaces:**
- Consumes: `Sessions::rebuild`, `RepoSession` (Task 5); `TabCache::invalidate` /
  `refresh_tab` (Task 1); `graphRowOf`, `RowCache.reset` (Tasks 5, 6); `side_panel` (Task 9).
- Produces:
  - ```rust
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)] pub struct Changes { pub refs: bool, pub worktree: bool }
    pub struct IgnoreMatcher { /* ignore::gitignore::Gitignore */ }
    impl IgnoreMatcher { pub fn load(runner: &GitRunner, root: &Path, git_dir: &Path) -> IgnoreMatcher; pub fn is_ignored(&self, path: &Path, is_dir: bool) -> bool }
    pub fn classify(root: &Path, git_dir: &Path, common_dir: &Path, path: &Path, ignore: &IgnoreMatcher) -> Changes;
    pub struct Debounce { /* quiet, max, first, last */ }
    impl Debounce { pub fn new(quiet: Duration, max: Duration) -> Debounce; pub fn push(&mut self, now: Instant); pub fn due(&self, now: Instant) -> bool; pub fn take(&mut self) }
    pub struct RepoWatcher { /* stops on drop */ }
    pub fn watch_repo(runner: &GitRunner, root: &Path, git_dir: &Path, common_dir: &Path, on_change: Box<dyn Fn(Changes) + Send>) -> Result<RepoWatcher, String>;
    ```
  - **Classification:** under `git_dir` or `common_dir`: `HEAD`, `packed-refs`, `refs/**`,
    `logs/refs/stash`, `worktrees/**` → `refs`; `index` → `worktree`; everything else there
    (`objects/**`, other `logs/**`, `*.lock`, `FETCH_HEAD`, …) → nothing. Elsewhere under
    `root`: ignored by `IgnoreMatcher` (root `.gitignore`, `.git/info/exclude`,
    `core.excludesFile`; nested `.gitignore` files are not read in Phase 1) → nothing, else
    `worktree`.
  - **Debounce:** quiet **300 ms**, max **2 s** from the first event of a burst.
  - Session: each `RepoSession` owns a `RepoWatcher` (created at `get_or_open`; `git_dir` from
    the tab's `RepoInfo`, `common_dir` from `git rev-parse --git-common-dir`, read-only). On
    `refs`: rebuild in the background (one rebuild at a time; changes during a rebuild cause
    exactly one more), invalidate the tab's cached `RepoInfo`, then emit Tauri event
    `repo-changed` with payload `{ root: string, generation: number, refs: boolean, worktree: boolean }`.
    `worktree`-only changes emit the event with `refs: false` (Phase 1 UI ignores them; Phase 2
    uses them).
  - UI on `repo-changed` with `refs: true` for the active tab: refresh tabs (HEAD), side panel and
    graph summary; reset the row cache to the new generation; **keep the scroll anchor** (the
    sha of the top visible row and the pixel offset into it → `graphRowOf` → same offset at the
    new row; if the commit is gone, keep `scrollTop` clamped) and **keep the selection** by sha
    (clear the details panel if the commit no longer exists).

- [ ] **Step 1: Write failing Rust tests** in `watch.rs`:
  - `classify_table`: a table of paths → expected `Changes`: `.git/HEAD` refs,
    `.git/refs/heads/x` refs, `.git/packed-refs` refs, `.git/logs/refs/stash` refs,
    `.git/objects/ab/cd` none, `.git/refs/heads/x.lock` none, `.git/index` worktree,
    `src/a.ts` worktree, `node_modules/x/y.js` (with `node_modules/` in `.gitignore`) none,
    common-dir refs for a linked worktree refs.
  - `debounce_quiet_and_max`: pushes at 0, 100, 200 ms → not due at 450, due at 500; continuous
    pushes every 100 ms → due at 2000 ms.
  - `watcher_reports_branch_creation`: watch a `TestRepo`, `git branch new` → callback with
    `refs: true` within 3 s.
  - `watcher_ignores_gitignored_dirs`: `.gitignore` = `node_modules/`, write
    `node_modules/a.js` → no callback within 1 s.
  - `burst_of_ref_changes_coalesces`: create 20 branches in a tight loop → at most 2 callbacks
    in the following 3 s.
- [ ] **Step 2: Write failing session test** `refs_change_triggers_rebuild`: open a session on a
  `TestRepo`, commit externally → within 3 s the session's generation increases and the new
  commit is row 0.
- [ ] **Step 3: Write failing UI test** in `GraphPane.test.tsx`: top visible row is sha `X` at
  row 10 with 5 px offset; a `repo-changed` event arrives and `graphRowOf(X)` returns 12 →
  `scrollTop == 12*24 + 5`; selection stays on its sha.
- [ ] **Step 4: Run** `cargo test --workspace && pnpm test` — expect FAIL.
- [ ] **Step 5: Implement.**
- [ ] **Step 6: Run** `cargo test --workspace && pnpm test && pnpm build` — expect PASS.
- [ ] **Step 7: Manual check** with a throwaway clone (`git clone ~/code/team-repo <scratch>/team-repo-clone`,
  never the original): in a terminal, create a branch and a commit in the clone → the graph
  updates within about a second without jumping; `touch node_modules/x` causes no refresh.
- [ ] **Step 8: Commit** `feat: live refresh with file watcher`.

---

### Task 11: Speed and memory check (Phase 1 done)

**Files:**
- Modify: `crates/gitlane-core/src/bin/gen-synthetic-repo.rs`, `scripts/measure-memory.mjs`,
  `scripts/lib/footprint.mjs` (label fix), `docs/measurements.md`

**Interfaces:**
- Consumes: `GITLANE_PERF` lines (Task 5/6), the generator (Phase 0).
- Produces:
  - Generator: merge commits carry the merged branch's file changes (fast-import `M` lines for
    every file the branch changed, with the branch tip's content), so first-parent diffs of
    merges are non-empty like real history. Same CLI, deterministic per seed.
  - `measure-memory.mjs gitlane`: captures the app's stdout, prints every `GITLANE_PERF` line it
    saw, labels sizes `MiB` consistently, keeps the settle timer from firing after an interrupt,
    and exits immediately on a second Ctrl-C.

- [ ] **Step 1: Write failing test** in the generator: `merges_change_the_tree`: `--commits 500
  --branches 20 --seed 7` → for at least 90% of merge commits, `git diff-tree --name-only <m>^1 <m>`
  is non-empty; existing shape tests still pass.
- [ ] **Step 2: Run** `cargo test -p gitlane-core --bin gen-synthetic-repo` — FAIL; implement; PASS.
- [ ] **Step 3: Regenerate** `~/code/.gitlane-fixtures/synthetic-100k` (delete the old one first —
  it is our own fixture, outside every repo) with defaults; confirm `commits=100000`.
- [ ] **Step 4: Update the script**, run `pnpm test` — PASS.
- [ ] **Step 5: Measure** with a release build (`pnpm tauri build`), settle 60 s:
  `node scripts/measure-memory.mjs gitlane --binary <release binary> --repo ~/code/team-repo` and the
  same with `--repo ~/code/.gitlane-fixtures/synthetic-100k`, three runs each. Record per-process
  rows, TOTAL, PEAK TOTAL and `first_paint` for each run in `docs/measurements.md` under
  "Phase 1", with date and git sha. Also run the ignored perf tests from Tasks 2 and 3 in release
  and record them.
- [ ] **Step 6: Check targets:** first paint < 500 ms (team-repo) and < 1 s (100k) in every run; idle
  TOTAL ≤ 300 MB in every run. If GitKraken is running with only team-repo open, record
  `node scripts/measure-memory.mjs gitkraken` and check ≤ one third; otherwise note it pending.
  If a target is missed, stop and report the numbers (do not tune silently).
- [ ] **Step 7: Commit** `chore: Phase 1 measurements`.

---

## Phase 1 done when

- `cargo test --workspace` and `pnpm test` pass; `pnpm build` succeeds.
- On team-repo and the 100k repo: the graph shows every branch with lanes and labels, scrolls
  smoothly end to end, find and solo/hide work, details and diffs (unified/split, ignore
  whitespace, merge parent, large-diff cap) work, the side panel lists everything with
  ahead/behind, and outside changes appear without losing scroll or selection.
- First paint and idle memory targets are met and recorded in `docs/measurements.md`.

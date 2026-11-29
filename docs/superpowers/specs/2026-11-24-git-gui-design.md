# Git GUI (GitKraken replacement) — Design

Date: 2026-11-24 · Status: draft for approval (rev. 2, after independent review) ·
Working name: TBD

## Intent and why

A personal desktop Git client to **replace GitKraken for daily work**. The owner
uses GitKraken every day on a large, busy team repo (~30 developers, ~100 commits
per day) and wants the same workflow with **much lower RAM use**. A lot of the
daily work is reviewing and tidying commits (many made by coding agents), rewriting
history, and pushing.

**Success test:** the owner can uninstall GitKraken. Every everyday action they
use there works here, reliably, on the big team repo.

Because that test is all-or-nothing and the scope is large, the work is split
into **phases that are each usable side by side with GitKraken** (see
Implementation phases). The owner gets value early and problems surface before
much is built on them.

## Goals (version 1)

GUI only. Everything below must work on the big team repo.

1. **Commit graph** — GitKraken-style graph of all branches with lanes, branch/tag
   labels, author, date, message. Smooth scrolling through the full history.
2. **Commit right-click menu** — everything in the owner's current GitKraken menu
   except AI items:
   - Checkout this commit (detached)
   - Create worktree from this commit
   - Create branch here
   - Cherry-pick commit
   - Rebase `<current branch>` onto this commit
   - Reset `<current branch>` to this commit → Soft / Mixed / Hard
   - Revert commit
   - Interactive rebase of the N children of this commit
   - Edit commit message, Drop commit, Move commit up, Move commit down
   - Copy commit SHA, Create patch from commit
   - Create tag here, Create annotated tag here
3. **View changes** — click a commit → file list + diff. Click the working-copy
   row ("WIP") → unstaged/staged files + diff.
   - **Merge commits** show their diff against the **first parent** by default
     (what the merge brought into the branch), with a toggle to pick another
     parent. (~35% of the test repo's commits are merges.)
   - **Huge diffs** (over a size cap, e.g. `package-lock.json` at 1.6 MB, or
     binary files) are collapsed with a "load anyway" button instead of being
     rendered automatically.
4. **Stage and commit** — stage/unstage whole file, a hunk, or selected lines;
   discard changes; commit message box with amend. Commit hooks (pre-commit,
   commit-msg) run as normal, their output streams live into a panel, and the
   UI stays responsive while they run.
5. **Remote** — fetch (with prune of deleted remote branches), pull, push,
   force-push. Uses the credentials/SSH setup the system `git` already has. No
   sign-in to any hosting service.
6. **Merge-conflict editor** — when merge/rebase/cherry-pick/revert stops on a
   conflict:
   - list conflicted files with their conflict type;
   - **text conflicts:** three-pane editor (ours / theirs / editable output) with
     per-chunk take-ours / take-theirs / take-both;
   - **file-level conflicts:** modified-vs-deleted, added-by-both, renamed, and
     binary files get a pick-a-side choice (keep ours / keep theirs / delete),
     not the text editor;
   - mark resolved; Continue / Skip / Abort the operation.
7. **Interactive rebase editor** — list of commits with pick / reword / squash /
   fixup / drop and drag to reorder, then start.
8. **Branches side panel** — local branches, remote branches, tags, stashes,
   worktrees.
   - Local branches: checkout, create, rename, delete, set upstream, show
     **ahead/behind** counts against upstream.
   - Remote branches: **double-click to create and check out a local tracking
     branch** (or check out the existing one); delete the remote branch (with
     confirmation).
   - Drag a branch onto another to merge or rebase.
9. **Stash** — save, apply, pop, drop.
10. **Multiple repos** — one tab per open repo; reopen last tabs on launch.
11. **Stays current** — reflects changes made outside the app (terminal, editor,
    coding agents) automatically.
12. **Find in graph** — search commits by message text or SHA (prefix), jump to
    and highlight matches, next/previous. The search runs in the Rust core over
    the whole history, not just loaded rows.
13. **Solo / hide branches** — solo one or more branches so the graph shows only
    commits reachable from them; hide branches to drop them from the graph.
    (Owner uses solo occasionally; hide is my call since it uses the same
    filter.)
14. **Restore previous HEAD** — after any reset, rebase, rewrite, cherry-pick or
    amend done in the app, a "Restore previous state" action (toast + menu item)
    moves the branch back to where it was before, using the reflog. A cheap
    safety net for frequent history rewriting; not a general undo/redo.

## Non-goals (version 1)

- **Anything AI** (recompose with AI, AI commit messages, etc.).
- **Hosting integration** — pull requests, issues, sign-in. The owner uses the
  hosting site in the browser. *Planned for later.* (The test repo is on
  Bitbucket, not GitHub.)
- Windows and Linux.
- General undo/redo (beyond "Restore previous HEAD"), file history/blame
  (*lifted by the owner on 2026-11-29 and built; see
  `docs/superpowers/plans/2026-11-29-small-fixes-and-file-views.md`*),
  submodule management, Git LFS UI, GitKraken-style workspaces/teams, built-in
  terminal, settings sync, commit signing.

## Anti-goals (fails even if it "works")

- **Memory use near GitKraken's.** Lower RAM is a reason this exists.
- **Sending the whole history to the UI at once.** The Rust core may hold a
  compact index of all commits; the UI only ever receives the rows it shows.
- **Behaving differently from terminal `git`.** Hooks, config, credentials,
  rebase results must match what `git` itself would do.
- **Losing work silently.** Destructive actions need a confirmation; failures
  must show `git`'s actual error.
- Freezing the UI during long operations (fetch, rebase, hooks, big diffs).

## Constraints

- macOS (Apple Silicon), single user — the owner.
- Big repo: thousands to tens of thousands of commits, growing; hundreds of
  remote branches; merge-heavy history.
- The owner is a frontend (React/TypeScript) developer; the UI should live where
  they are fastest.
- Must use the system `git` and its existing credentials/SSH agent/config.

## Approaches considered

| | Trade-off | Decision |
|---|---|---|
| **A. Tauri 2 (Rust core + React/TS UI in the macOS WebKit view)** | Well below Electron's memory (no bundled Chromium); mature web editor components; native text input; owner's own stack, fast iteration. Somewhat more memory than a fully native UI. | **Chosen** |
| C. Native Rust UI with GPUI (Zed's framework) + gpui-component | Lowest memory; proven by GPUI Git clients (GitComet, rgitui). But pre-1.0 with frequent breaking changes, all UI in Rust with slow rebuilds, more of the merge editor built by hand, macOS input-method handling still being fixed. | Rejected: slower to reach daily-use quality |
| B. Native Swift app | Very light, most Mac-like, but graph/diff/merge editor much more work and a new language. | Rejected |
| Electron | What GitKraken uses; fails the memory anti-goal. | Rejected |

The owner chose **A** after comparing A and C.

## How it's built (decided)

**Shell:** Tauri 2, **one web view for the whole app** (repo tabs are UI tabs,
not separate windows or web views). **UI:** React + TypeScript (Vite).
**Editor component:** CodeMirror 6 (lighter than Monaco; fits the memory budget).

**Rust core, two paths to Git:**
- **gitoxide (`gix`) for history reads** — commit walk, refs, commit details,
  and diffs of **committed** history (commit vs parent). Fast and in-process.
- **System `git` CLI for everything touching the working copy or index, and all
  writes:**
  - working-copy status: `git status --porcelain=v2`;
  - **working-copy and staged diffs come from `git diff`**, and hunk/line
    staging builds a patch from that output and applies it with
    `git apply --cached --recount`. Never build index patches from `gix` diff
    output (risk of corrupting the index through whitespace/attribute/rename
    differences);
  - commit, checkout, reset, rebase, cherry-pick, revert, merge, stash, tag,
    worktree, fetch/pull/push.
  - Run with prompts off, stream output, surface `git`'s stderr on failure.
  - Read-only status/diff calls use `--no-optional-locks` /
    `GIT_OPTIONAL_LOCKS=0` so they don't rewrite `.git/index` (which would
    retrigger the file watcher).

**Graph at scale:**
- On open, the Rust core builds a **compact in-memory index of all commits**
  (ids, parents, refs; ~4 MB per 100k commits), using Git's commit-graph file
  when present. Search, solo/hide and lane layout run over this index.
- Lane layout is computed in Rust; the UI requests **rows by range** as you
  scroll. Only visible rows are rendered (virtualized list); lanes are drawn on
  a canvas per visible window.
- **Speed target:** first graph paint under **500 ms** on the test repo and
  under **1 s** on the synthetic 100k-commit repo, on the owner's Mac.
- Background fetch and live refresh **keep scroll position and selection**.

**Conflict editor (custom-built):** no off-the-shelf component does a three-way
ours/theirs/output editor (`@codemirror/merge` is two-way only; VS Code's merge
editor is not part of Monaco). The Rust core reads index stages 1/2/3 (base,
ours, theirs) and computes the conflict chunks (equivalent to
`git merge-file --diff3`); the UI renders three CodeMirror panes and applies
per-chunk choices to the output pane. File-level conflict types are detected
from the index stages and `git status` and handled with pick-a-side actions.

**Interactive rebase and single-commit edits** (edit message, drop, move up/down)
run `git rebase -i` with the app writing the **whole todo file** via
`GIT_SEQUENCE_EDITOR`; reword/squash messages are supplied via `GIT_EDITOR`
pointing to a helper (the app's own binary in a helper mode). Before starting:
block or auto-stash if the working tree is dirty, and detect an operation
already in progress. The user's `rebase.updateRefs` setting is respected (it may
move other branches; show that in the result).

**Operation in progress:** whenever a merge/rebase/cherry-pick/revert is in
progress (started here or in the terminal), a banner shows it with Continue /
Skip / Abort. Until Phase 4 ships, conflicts are resolved in the editor or
terminal and then continued from this banner.

**Force-push** uses `--force-with-lease`. **Destructive actions** (hard reset,
drop commit, discard changes, delete branch, delete remote branch, force-push)
ask for confirmation.

**Live updates:** watch the working tree and `.git` (refs, HEAD, index),
**skipping ignored directories** (`node_modules`, `dist`, …), debounced, and
suppressed while the app's own `git` command is running.

**Layout (GitKraken-style, dark theme):**
```
┌ toolbar: repo tabs · fetch · pull · push · branch · stash ───────────┐
├ side panel ─┬──────── commit graph ──────────────┬─ details panel ───┤
│ local       │ ○ WIP (3 files)                     │ commit message    │
│ remote      │ ● fix word spacing          main    │ author, date, SHA │
│ tags        │ ● add convert()                     │ changed files     │
│ stashes     │ ● XHTML rendering  (right-click →)  │ — or, on WIP —    │
│ worktrees   │ ● ...                                │ unstaged/staged   │
│             │                                      │ + commit box      │
└─────────────┴──────────────────────────────────────┴───────────────────┘
Clicking a file opens its diff in the centre area (Esc returns to graph).
Conflicts open the three-pane merge editor in the centre area.
```

## Calls made after builder review (owner may override)

- **Remote details:** pushing a branch with no upstream sets it (`-u origin`).
  Pull follows the repo's `git` config by default, with a toolbar dropdown for
  merge / rebase / fast-forward only (as GitKraken). Background fetch every
  minute, configurable, off-able.
- **Diff view:** unified and split modes, plus an "ignore whitespace" toggle.
- **Small conveniences:** "Open in editor" and "Reveal in Finder" on files and
  repos.
- **History rewrites and merge commits:** edit message / drop / move up / move
  down / interactive rebase are offered only for commits on the first-parent
  path of the checked-out branch. If the range to rewrite contains a merge
  commit, those items are disabled with a tooltip saying why — never silently
  flatten merges. ("Children" of a commit = the first-parent path from it to
  HEAD.)
- **Environment and credentials:** the owner uses Homebrew `git` 2.51
  (`/opt/homebrew/bin/git`), the standard macOS SSH agent, and does **not** sign
  commits. An app opened from Finder doesn't get the shell's `PATH` or
  `SSH_AUTH_SOCK`, so at launch the app reads them from the user's login shell
  (this also makes `node`/`nvm` available to commit hooks) and uses Homebrew
  `git` if present. If `git` needs a passphrase or password, the app shows
  git's error and suggests the terminal.

## Test repo

The owner's team repo is available locally at `~/code/team-repo` (Angular app,
Bitbucket remote). Measured 2026-11-24:

| | |
|---|---|
| Commits (all refs) | 6,560 (since 2020; ~2,600 in the last year) |
| Merge commits | 2,305 (~35%) |
| Local / remote branches | 44 / 547 |
| Tags | 0 |
| Tracked files | 2,560 |
| Working tree on disk | 925 MB, mostly ignored `node_modules`, `dist` |
| `.git` | 66 MB, commit-graph file present |
| Largest common diff | `package-lock.json`, 1.6 MB |
| Hooks / LFS / submodules | none / none / none |

Implications:
- **Use it read-only for testing**, or a clone of it, never the owner's working
  copy for write operations. Write operations are tested on throwaway repos.
- The history is merge-heavy, so the lane layout must handle many merges and
  many parallel lanes well; 547 remote branches make solo/hide important.
- The plan includes a generated **synthetic repo of ~100k commits** (with
  merges and many branches) for scale testing.

## Performance target and how it's measured

**Baseline:** GitKraken used ~904 MB across 9 processes on 2026-11-24 with
several of the owner's repos open (~450 MB earlier that day). That is not a
like-for-like number, so the comparison is re-measured:

- **Method:** sum the **physical memory footprint** (as Activity Monitor's
  "Memory" column / `footprint` reports it) of **all** the app's processes,
  including the WebKit helper processes (WebContent, Networking, GPU).
  The same script measures GitKraken.
- **Same conditions:** both apps with **only `~/code/team-repo` open**, after the
  graph has loaded and settled for 1 minute.
- **Idle target:** at most **one third of GitKraken's** figure under the same
  conditions, and no more than **300 MB**.
- **Peak target:** with a large diff (`package-lock.json`) or the conflict
  editor open: no more than **450 MB**, and back under the idle target within
  a minute of closing it.
- A measurement script is part of Phase 0 and is run at the end of every phase.

## Implementation phases

Each phase ends usable on its own, side by side with GitKraken, and with the
memory measurement re-run. Each phase gets its own implementation plan.

**Phase 0 — Foundation**
- Tauri 2 + React/TS + Vite project, Rust workspace with a separate `core`
  crate (Git logic, no UI) and the Tauri app crate.
- Login-shell environment capture, `git` discovery, a `git` command runner
  (prompts off, streamed output, stderr surfaced, optional locks off for reads).
- Open a repo, repo tabs (one web view), restore tabs on launch.
- Test harness that builds throwaway repos; synthetic 100k-commit repo
  generator; memory measurement script.
- *Done when:* the app opens `~/code/team-repo` in a tab and the scripts run.

**Phase 1 — Read-only viewer** (replaces GitKraken for *looking*)
- Compact commit index, lane layout, paged rows, virtualized graph with canvas
  lanes, branch/tag labels.
- Commit details panel; committed-history diffs (unified/split, ignore
  whitespace, merge-commit first-parent rule, huge-diff cap).
- Side panel lists (local/remote branches, tags, stashes, worktrees) with
  ahead/behind.
- Find in graph (message/SHA); solo/hide branches.
- Live refresh (watcher with ignores); copy SHA, open in editor, reveal in
  Finder.
- *Done when:* graph speed targets and idle memory target are met on team-repo and
  the 100k repo.

**Phase 2 — Everyday changes** (replaces GitKraken for *daily commit/push*)
- WIP row; working-copy and staged diffs from `git diff`; stage/unstage file,
  hunk, lines; discard; commit, amend; streamed hook output.
- Fetch (prune, background every minute), pull (mode dropdown), push (set
  upstream), force-push with lease.
- Branch actions: checkout, create, rename, delete, set upstream; remote branch
  double-click checkout and delete.
- Stash save/apply/pop/drop; tags (plain and annotated).
- Simple commit-menu items: checkout commit, create branch here, create
  worktree, cherry-pick, revert, reset soft/mixed/hard, create patch.
- Operation-in-progress banner (Continue / Skip / Abort; conflicts resolved
  outside the app for now).
- Restore previous HEAD.
- *Done when:* a normal day's commit/push work needs no GitKraken.

**Phase 3 — History rewriting**
- Interactive rebase editor (pick/reword/squash/fixup/drop, drag to reorder).
- Edit message, drop, move up/down; rebase current branch onto commit; drag
  branch onto branch to merge/rebase.
- Merge-in-range rule (disable with tooltip), dirty-tree handling,
  `GIT_EDITOR` helper for messages.
- *Done when:* the owner's agent-commit tidy-up workflow needs no GitKraken.

**Phase 4 — Conflicts**
- Conflicted-file list with types; three-pane text conflict editor with
  per-chunk actions; file-level conflict actions; mark resolved; continue /
  skip / abort integrated with the banner.
- Peak memory target checked with the conflict editor open.
- *Done when:* conflicts during rebase/cherry-pick/merge are resolved fully in
  the app.

**Phase 5 — Switch over**
- Keyboard shortcuts (GitKraken-like where sensible), rough edges found while
  using Phases 1–4 daily, final memory/speed measurements.
- *Done when:* the owner uninstalls GitKraken (the success test).

## Left to the builder

- State management, styling approach, component structure.
- Graph lane algorithm details, page size, caching strategy.
- File-watcher implementation and debounce timing.
- Huge-diff size cap value.
- Keyboard shortcuts (follow GitKraken's where sensible).
- App name and icon (owner to name it).
- Test strategy: Rust core tested against throwaway repos built in tests; UI
  tested at the level the plan sees fit.

## Later (not version 1)

Hosting integration (pull requests, sign-in — Bitbucket first, since that's the
team's host), general undo/redo, file history and blame (*lifted by the owner on 2026-11-29 and
built; see `docs/superpowers/plans/2026-11-29-small-fixes-and-file-views.md`*),
commit signing, Windows and Linux builds, AI features.

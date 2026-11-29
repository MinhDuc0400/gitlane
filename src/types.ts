export type HeadState =
  | { kind: "Branch"; name: string }
  | { kind: "Detached"; sha: string }
  | { kind: "Unborn"; name: string };

export interface RepoInfo {
  root: string;
  git_dir: string;
  name: string;
  head: HeadState;
}

export interface TabView {
  path: string;
  repo: RepoInfo | null;
  error: string | null;
}

export interface TabsView {
  tabs: TabView[];
  active: number | null;
}

export type RefKind = "LocalBranch" | "RemoteBranch" | "Tag" | "DetachedHead";

export interface RefLabel {
  full: string;
  name: string;
  kind: RefKind;
  is_head: boolean;
}

export interface GraphFilter {
  solo: string[];
  hidden: string[];
}

export type SegKind = "Pass" | "ToNode" | "FromNode";

export interface Segment {
  kind: SegKind;
  lane: number;
  color: number;
}

export interface GraphRow {
  row: number;
  sha: string;
  summary: string;
  author: string;
  time: number;
  refs: RefLabel[];
  is_head: boolean;
  lane: number;
  color: number;
  segments: Segment[];
}

export interface GraphSummary {
  generation: number;
  len: number;
  width: number;
  filter: GraphFilter;
}

export interface RowsPage {
  generation: number;
  start: number;
  rows: GraphRow[];
}

/** Backend event `repo-changed`: refs (the graph was rebuilt) or the working copy changed. */
export interface RepoChangedEvent {
  root: string;
  generation: number;
  refs: boolean;
  worktree: boolean;
}

export interface FindResult {
  generation: number;
  rows: number[];
}

export interface Person {
  name: string;
  email: string;
  time: number;
}

export interface CommitDetails {
  sha: string;
  parents: string[];
  author: Person;
  committer: Person;
  message: string;
}

export type FileStatus = "Added" | "Modified" | "Deleted" | "Renamed" | "Copied" | "TypeChanged";

export interface FileChange {
  path: string;
  old_path: string | null;
  status: FileStatus;
  additions: number;
  deletions: number;
  binary: boolean;
}

export type LineKind = "Context" | "Add" | "Del";

export interface DiffLine {
  kind: LineKind;
  old_no: number | null;
  new_no: number | null;
  text: string;
  no_eol: boolean;
}

export interface Hunk {
  header: string;
  old_start: number;
  old_lines: number;
  new_start: number;
  new_lines: number;
  lines: DiffLine[];
}

export interface FileDiff {
  path: string;
  old_path: string | null;
  binary: boolean;
  too_large: { lines: number; bytes: number } | null;
  hunks: Hunk[];
}

export interface LocalBranch {
  name: string;
  full: string;
  sha: string;
  upstream: string | null;
  ahead: number;
  behind: number;
  gone: boolean;
  is_head: boolean;
}

export interface RemoteBranch {
  name: string;
  full: string;
  remote: string;
  sha: string;
}

export interface TagRef {
  name: string;
  full: string;
  sha: string;
}

export interface StashEntry {
  index: number;
  name: string;
  sha: string;
  message: string;
}

export interface Worktree {
  path: string;
  branch: string | null;
  sha: string | null;
  is_current: boolean;
  locked: boolean;
  prunable: boolean;
}

export interface SidePanelData {
  local: LocalBranch[];
  remote: RemoteBranch[];
  tags: TagRef[];
  stashes: StashEntry[];
  worktrees: Worktree[];
  /** One message per section that failed to load (that section is empty). */
  errors: string[];
}

// ---- Working copy (Phase 2) ----

export type WipStatus =
  | "Added"
  | "Modified"
  | "Deleted"
  | "Renamed"
  | "Copied"
  | "TypeChanged"
  | "Untracked"
  | "Conflicted";

export interface WipFile {
  path: string;
  old_path: string | null;
  status: WipStatus;
}

export type OperationKind = "Merge" | "Rebase" | "CherryPick" | "Revert";

/** A merge, rebase, cherry-pick or revert in progress. */
export interface Operation {
  kind: OperationKind;
  step: number | null;
  total: number | null;
  head_name: string | null;
}

export interface WorkingStatus {
  /** HEAD sha; null on an unborn branch. */
  head: string | null;
  /** Short branch name; null when detached. */
  branch: string | null;
  upstream: string | null;
  ahead: number;
  behind: number;
  staged: WipFile[];
  unstaged: WipFile[];
  conflicted: WipFile[];
  operation: Operation | null;
}

/** A working-copy or staged diff; `hash` identifies the exact patch for hunk/line actions. */
export type WorkingDiff = FileDiff & { hash: string | null };

// ---- Ops (every write goes through `run_op`) ----

export type PatchAction = "Stage" | "Unstage" | "Discard";

/** `Default` follows the repo's own config (`pull.rebase`, `pull.ff`). */
export type PullMode = "Default" | "Merge" | "Rebase" | "FfOnly";

export type Op =
  | { kind: "StageFiles"; paths: string[] }
  | { kind: "UnstageFiles"; paths: string[] }
  | { kind: "StageAll" }
  | { kind: "UnstageAll" }
  | { kind: "DiscardFiles"; paths: string[] }
  | { kind: "DiscardAll" }
  | { kind: "Patch"; action: PatchAction; path: string; hunk: number; lines: number[] | null; hash: string }
  | { kind: "Commit"; message: string; amend: boolean }
  /** `background`: auto-fetch (skipped, not failed, while another remote op runs). */
  | { kind: "Fetch"; background: boolean }
  | { kind: "Pull"; mode: PullMode }
  | { kind: "Push"; force: boolean }
  | { kind: "Checkout"; name: string }
  /** `name` is the remote-tracking name, e.g. `origin/feature/x`. */
  | { kind: "CheckoutRemote"; remote: string; name: string }
  /** `start` must be a commit sha. */
  | { kind: "CreateBranch"; name: string; start: string | null; checkout: boolean }
  | { kind: "RenameBranch"; old: string; new: string }
  | { kind: "DeleteBranch"; name: string; force: boolean }
  | { kind: "SetUpstream"; branch: string; upstream: string | null }
  | { kind: "DeleteRemoteBranch"; remote: string; branch: string }
  | { kind: "StashSave"; message: string | null }
  | { kind: "StashApply"; sha: string }
  | { kind: "StashPop"; sha: string }
  | { kind: "StashDrop"; sha: string }
  | { kind: "CreateTag"; name: string; sha: string; message: string | null }
  | { kind: "DeleteTag"; name: string }
  | { kind: "CheckoutDetached"; sha: string }
  /** `path`: absolute, missing or an empty dir; a new `branch`, or detached when null. */
  | { kind: "CreateWorktree"; path: string; sha: string; branch: string | null }
  | { kind: "CherryPick"; sha: string }
  | { kind: "Revert"; sha: string }
  /** `Keep` is refused (restore only). */
  | { kind: "Reset"; sha: string; mode: ResetMode }
  /** Continue / skip / abort the merge, rebase, cherry-pick or revert in progress. */
  | { kind: "Continue" }
  | { kind: "Skip" }
  | { kind: "Abort" }
  | { kind: "Rebase"; base: string | null; head: string; todo: TodoItem[]; autostash: boolean }
  | { kind: "EditCommit"; sha: string; edit: CommitEdit; autostash: boolean }
  /** `onto`: a sha or a local / remote-tracking branch name. */
  /** `branch`: the full ref it was offered for (`refs/heads/main`); the core refuses when HEAD is elsewhere. */
  | { kind: "RebaseOnto"; onto: string; autostash: boolean; branch: string | null }
  | { kind: "Merge"; name: string; branch: string | null }
  | { kind: "Restore"; point: RestorePoint }
  | { kind: "ResolveFile"; path: string; content: string }
  | { kind: "TakeSide"; path: string; side: Side };

export type Side = "Ours" | "Theirs";

export type ConflictKind =
  | "BothModified"
  | "BothAdded"
  | "BothDeleted"
  | "ModifiedByUsDeletedByThem"
  | "DeletedByUsModifiedByThem"
  | "AddedByUs"
  | "AddedByThem"
  | "Submodule";

/**
 * `text`: a both-modified conflict of regular files with UTF-8 sides, so the editor applies;
 * otherwise pick a side. `submodule`: a stage is a gitlink; `kind` still says which sides exist.
 */
export interface ConflictFile {
  path: string;
  kind: ConflictKind;
  text: boolean;
  submodule: boolean;
}

/** `ours` / `theirs`: stage 2 / 3 text. `output`: the working-tree file as it is now. */
export interface ConflictDoc {
  file: ConflictFile;
  ours: string;
  theirs: string;
  output: string;
}

export type RebaseAction = "Pick" | "Reword" | "Squash" | "Fixup" | "Drop";

export interface TodoItem {
  sha: string;
  action: RebaseAction;
  message: string | null;
}

export interface PlanCommit {
  sha: string;
  summary: string;
  message: string;
  author: string;
  time: number;
}

/** Oldest first. `base`: the commit the list starts after; null = from the root commit. */
export interface RebasePlan {
  base: string | null;
  head: string;
  branch: string;
  commits: PlanCommit[];
}

/** Each `*_blocked` is the reason (shown as given) or null when allowed. */
export interface RewriteInfo {
  branch: string | null;
  is_head: boolean;
  children: number;
  edit_blocked: string | null;
  move_down_blocked: string | null;
  children_blocked: string | null;
  onto_blocked: string | null;
}

export type CommitEdit =
  | { type: "Reword"; message: string }
  | { type: "Drop" }
  | { type: "MoveUp" }
  | { type: "MoveDown" };

export type ResetMode = "Soft" | "Mixed" | "Hard" | "Keep";

/** Enough to undo an op that moved a ref: `git reset --<mode> <before>` on `branch`. */
export interface RestorePoint {
  label: string;
  before: string;
  after: string;
  /** Full ref name; null when HEAD was detached. */
  branch: string | null;
  mode: ResetMode;
}

export interface OpResult {
  message: string | null;
  restore: RestorePoint | null;
  open_path: string | null;
  skipped: boolean;
}

/** Backend event `op-output`: one line of a running op's output. */
export interface OpOutputEvent {
  root: string;
  op_id: number;
  line: string;
  stderr: boolean;
}

/** One commit that touched a file; `path` is the file's name at that commit. */
export interface FileCommit {
  sha: string;
  summary: string;
  author: string;
  /** Author time, seconds since the epoch. */
  time: number;
  path: string;
  /** "A", "M", "D" or "R" (a rename sets `old_path`). */
  status: string;
  old_path: string | null;
}

export interface FileHistory {
  commits: FileCommit[];
  /** Another page follows this one. */
  more: boolean;
}

/** Consecutive final lines `start..start + count` (1-based) from one commit. */
export interface BlameChunk {
  /** 40 zeros for lines that are not committed yet. */
  sha: string;
  start: number;
  count: number;
  author: string;
  /** Author time, seconds since the epoch. */
  time: number;
  summary: string;
  /** The file's name in that commit. */
  path: string;
  boundary: boolean;
  uncommitted: boolean;
}

export interface Blame {
  chunks: BlameChunk[];
  lines: string[];
  /** Too big to blame; `chunks` and `lines` are empty. */
  too_large: boolean;
  /** The content has a NUL byte; `chunks` and `lines` are empty. */
  binary: boolean;
}

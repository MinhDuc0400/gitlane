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
}

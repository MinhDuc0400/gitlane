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

export interface FindResult {
  generation: number;
  rows: number[];
}

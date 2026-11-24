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

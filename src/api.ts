import { invoke } from "@tauri-apps/api/core";
import type {
  Blame,
  CommitDetails,
  FileChange,
  FileDiff,
  FileHistory,
  FindResult,
  GraphFilter,
  GraphSummary,
  Op,
  OpResult,
  RebasePlan,
  RewriteInfo,
  ConflictDoc,
  ConflictFile,
  RowsPage,
  SidePanelData,
  TabsView,
  WorkingDiff,
  WorkingStatus,
} from "./types";

export const getTabs = () => invoke<TabsView>("get_tabs");
export const openRepoTab = (path: string) => invoke<TabsView>("open_repo_tab", { path });
export const closeTab = (path: string) => invoke<TabsView>("close_tab", { path });
export const setActiveTab = (path: string) => invoke<TabsView>("set_active_tab", { path });
export const refreshTab = (path: string) => invoke<TabsView>("refresh_tab", { path });

export const graphOpen = (root: string) => invoke<GraphSummary>("graph_open", { root });
export const graphRows = (root: string, start: number, count: number) =>
  invoke<RowsPage>("graph_rows", { root, start, count });
export const graphFind = (root: string, query: string) =>
  invoke<FindResult>("graph_find", { root, query });
export const graphSetFilter = (root: string, filter: GraphFilter) =>
  invoke<GraphSummary>("graph_set_filter", { root, filter });
export const graphRowOf = (root: string, sha: string) =>
  invoke<number | null>("graph_row_of", { root, sha });
export const sidePanel = (root: string) => invoke<SidePanelData>("side_panel", { root });
export const reportPerf = (name: string, ms: number) => invoke<void>("report_perf", { name, ms });
/** `[sha, path]` from `GITLANE_PERF_DIFF` (set by the memory script), else null. */
export const perfDiffTarget = () => invoke<[string, string] | null>("perf_diff_target");

export const commitDetails = (root: string, sha: string) =>
  invoke<CommitDetails>("commit_details", { root, sha });
export const rewriteInfo = (root: string, sha: string) => invoke<RewriteInfo>("rewrite_info", { root, sha });
export const rebasePlan = (root: string, base: string | null) =>
  invoke<RebasePlan>("rebase_plan", { root, base });
export const conflictFiles = (root: string) => invoke<ConflictFile[]>("conflict_files", { root });
export const conflictDoc = (root: string, path: string) => invoke<ConflictDoc>("conflict_doc", { root, path });
/** `parent` is 1-based; null means the first parent. */
export const commitFiles = (root: string, sha: string, parent: number | null) =>
  invoke<FileChange[]>("commit_files", { root, sha, parent });
/** The commits that touched `path`, newest first; `rev` is a full commit id or null for HEAD. */
export const fileHistory = (root: string, path: string, rev: string | null, skip: number) =>
  invoke<FileHistory>("file_history", { root, path, rev, skip });
export const fileBlame = (root: string, path: string, rev: string | null) =>
  invoke<Blame>("file_blame", { root, path, rev });
export const fileDiff = (
  root: string,
  sha: string,
  parent: number | null,
  path: string,
  oldPath: string | null,
  ignoreWhitespace: boolean,
  force: boolean,
) => invoke<FileDiff>("file_diff", { root, sha, parent, path, oldPath, ignoreWhitespace, force });
export const openInEditor = (path: string) => invoke<void>("open_in_editor", { path });
export const revealInFinder = (path: string) => invoke<void>("reveal_in_finder", { path });
/** Writes the commit's patch (`git format-patch`) to `dest`, an absolute file path. */
export const createPatch = (root: string, sha: string, dest: string) =>
  invoke<void>("create_patch", { root, sha, dest });

/** Every write to a repo. `opId` names the op for `opCancel` and its `op-output` events. */
export const runOp = (root: string, opId: number, op: Op) => invoke<OpResult>("run_op", { root, opId, op });
/** False when no op with this id is running. */
export const opCancel = (opId: number) => invoke<boolean>("op_cancel", { opId });
export const workingStatus = (root: string) => invoke<WorkingStatus>("working_status", { root });
export const workingDiff = (
  root: string,
  path: string,
  oldPath: string | null,
  staged: boolean,
  untracked: boolean,
  ignoreWhitespace: boolean,
  force: boolean,
) => invoke<WorkingDiff>("working_diff", { root, path, oldPath, staged, untracked, ignoreWhitespace, force });

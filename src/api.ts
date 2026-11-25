import { invoke } from "@tauri-apps/api/core";
import type {
  CommitDetails,
  FileChange,
  FileDiff,
  FindResult,
  GraphFilter,
  GraphSummary,
  RowsPage,
  SidePanelData,
  TabsView,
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

export const commitDetails = (root: string, sha: string) =>
  invoke<CommitDetails>("commit_details", { root, sha });
/** `parent` is 1-based; null means the first parent. */
export const commitFiles = (root: string, sha: string, parent: number | null) =>
  invoke<FileChange[]>("commit_files", { root, sha, parent });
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

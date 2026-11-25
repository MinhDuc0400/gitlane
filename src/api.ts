import { invoke } from "@tauri-apps/api/core";
import type { FindResult, GraphFilter, GraphSummary, RowsPage, TabsView } from "./types";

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
export const reportPerf = (name: string, ms: number) => invoke<void>("report_perf", { name, ms });

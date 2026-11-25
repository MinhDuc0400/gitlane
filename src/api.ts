import { invoke } from "@tauri-apps/api/core";
import type { TabsView } from "./types";

export const getTabs = () => invoke<TabsView>("get_tabs");
export const openRepoTab = (path: string) => invoke<TabsView>("open_repo_tab", { path });
export const closeTab = (path: string) => invoke<TabsView>("close_tab", { path });
export const setActiveTab = (path: string) => invoke<TabsView>("set_active_tab", { path });
export const refreshTab = (path: string) => invoke<TabsView>("refresh_tab", { path });

import { invoke } from "@tauri-apps/api/core";
import type { TabsView } from "./types";

export const getTabs = () => invoke<TabsView>("get_tabs");
export const openRepoTab = (path: string) => invoke<TabsView>("open_repo_tab", { path });
export const closeTab = (index: number) => invoke<TabsView>("close_tab", { index });
export const setActiveTab = (index: number) => invoke<TabsView>("set_active_tab", { index });

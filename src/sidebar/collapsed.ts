const KEY = "gitlane.sidebar.collapsed";

/** Whether the side panel was left collapsed. Expanded when nothing was saved or storage is unavailable. */
export function loadSideCollapsed(): boolean {
  try {
    return localStorage.getItem(KEY) === "1";
  } catch {
    return false;
  }
}

export function saveSideCollapsed(collapsed: boolean): void {
  try {
    localStorage.setItem(KEY, collapsed ? "1" : "0");
  } catch {
    // The choice just is not remembered.
  }
}

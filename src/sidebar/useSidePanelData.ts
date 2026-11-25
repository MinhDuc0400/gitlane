import { useEffect, useState } from "react";
import { sidePanel } from "../api";
import type { SidePanelData } from "../types";

/**
 * Side-panel data for `root`, loaded when the repo becomes active and again whenever `reloadKey`
 * changes (the filter). Live refresh on ref changes comes later.
 */
export function useSidePanelData(root: string | null, reloadKey: string, onError: (message: string) => void) {
  const [state, setState] = useState<{ root: string; data: SidePanelData } | null>(null);

  useEffect(() => {
    if (!root) return;
    let stale = false;
    Promise.resolve(sidePanel(root)).then(
      (data) => !stale && data && setState({ root, data }),
      (e) => !stale && onError(typeof e === "string" ? e : e instanceof Error ? e.message : String(e)),
    );
    return () => {
      stale = true;
    };
    // `onError` is stable in App (a callback over a ref).
  }, [root, reloadKey]);

  // Another repo's data is never shown while this one loads.
  return state && state.root === root ? state.data : null;
}

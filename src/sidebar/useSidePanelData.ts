import { useCallback, useEffect, useState } from "react";
import { sidePanel } from "../api";
import type { SidePanelData } from "../types";

const message = (e: unknown) => (typeof e === "string" ? e : e instanceof Error ? e.message : String(e));

/**
 * Side-panel data for `root`, loaded when the repo becomes active and again whenever `reloadKey`
 * changes (the filter, or refs changed outside the app) or `retry` is called. A failed load keeps
 * the last data (if any) and reports `error`.
 */
export function useSidePanelData(root: string | null, reloadKey: string) {
  const [state, setState] = useState<{ root: string; data: SidePanelData } | null>(null);
  const [failure, setFailure] = useState<{ root: string; message: string } | null>(null);
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    if (!root) return;
    let stale = false;
    Promise.resolve(sidePanel(root)).then(
      (data) => {
        if (stale || !data) return;
        setState({ root, data });
        setFailure(null);
      },
      (e) => !stale && setFailure({ root, message: message(e) }),
    );
    return () => {
      stale = true;
    };
  }, [root, reloadKey, attempt]);

  const retry = useCallback(() => setAttempt((n) => n + 1), []);

  // Another repo's data or error is never shown while this one loads.
  return {
    data: state && state.root === root ? state.data : null,
    error: failure && failure.root === root ? failure.message : null,
    retry,
  };
}

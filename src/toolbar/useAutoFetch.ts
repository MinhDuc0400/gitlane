import { useEffect, useRef, useState } from "react";
import type { OpOutcome } from "../ops/useOps";

/**
 * Runs `fetch` every `minutes` (off when `minutes <= 0` or there is no repo). The timer
 * restarts when `root` or `minutes` changes; a tick is skipped while the previous fetch still
 * runs. `lastError` is the last failed fetch's error, cleared by the next success.
 */
export function useAutoFetch(
  root: string | null,
  minutes: number,
  fetch: () => Promise<OpOutcome>,
): { lastError: string | null } {
  const [lastError, setLastError] = useState<string | null>(null);
  const fetchRef = useRef(fetch);
  fetchRef.current = fetch;
  const inFlight = useRef(false);

  // An error belongs to the repo it came from.
  useEffect(() => setLastError(null), [root]);

  useEffect(() => {
    if (!root || minutes <= 0) return;
    let disposed = false;
    const timer = setInterval(() => {
      if (inFlight.current) return;
      inFlight.current = true;
      void fetchRef
        .current()
        .then((out) => {
          if (disposed) return;
          if (out.ok) {
            if (!out.result.skipped) setLastError(null);
          } else if (!out.cancelled) {
            setLastError(out.error);
          }
        })
        .finally(() => {
          inFlight.current = false;
        });
    }, minutes * 60_000);
    return () => {
      disposed = true;
      clearInterval(timer);
    };
  }, [root, minutes]);

  return { lastError };
}

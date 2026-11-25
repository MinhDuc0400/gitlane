import { listen } from "@tauri-apps/api/event";
import { useEffect, useRef, useState } from "react";
import { workingStatus } from "../api";
import type { RepoChangedEvent, WorkingStatus } from "../types";

const message = (e: unknown) => (typeof e === "string" ? e : e instanceof Error ? e.message : String(e));

/**
 * The working-copy status of `root`: loaded when the root changes and on every `repo-changed`
 * for it (refs or worktree). The latest request wins; `version` counts applied loads, so a diff
 * can reload when the status did.
 */
export function useWorkingStatus(root: string | null, onError: (m: string) => void) {
  const [state, setState] = useState<{ root: string; status: WorkingStatus; version: number } | null>(null);
  const seq = useRef(0);
  const onErrorRef = useRef(onError);
  onErrorRef.current = onError;

  useEffect(() => {
    if (!root) return;
    const load = () => {
      const mine = ++seq.current;
      workingStatus(root).then(
        (status) => {
          if (mine !== seq.current) return;
          setState((s) => ({ root, status, version: (s?.root === root ? s.version : 0) + 1 }));
        },
        (e) => mine === seq.current && onErrorRef.current(message(e)),
      );
    };
    load();
    let off: (() => void) | undefined;
    let disposed = false;
    void listen<RepoChangedEvent>("repo-changed", (e) => {
      if (e.payload.root === root && (e.payload.refs || e.payload.worktree)) load();
    }).then((un) => {
      if (disposed) un();
      else off = un;
    });
    return () => {
      disposed = true;
      off?.();
      seq.current++; // replies for this root are now stale
    };
  }, [root]);

  // Another repo's status is never shown while this one loads.
  const mine = state && state.root === root ? state : null;
  return { status: mine?.status ?? null, version: mine?.version ?? 0 };
}

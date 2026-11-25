import { listen } from "@tauri-apps/api/event";
import { type MutableRefObject, type RefObject, useEffect, useLayoutEffect, useRef, useState } from "react";
import { graphOpen, graphRowOf } from "../api";
import type { GraphSummary, RepoChangedEvent } from "../types";
import { ROW_HEIGHT } from "./lanes";
import type { RowCache } from "./rowCache";

interface Opts {
  root: string;
  scrollRef: RefObject<HTMLDivElement>;
  cache: RowCache;
  /** The pane's open counter: a reply for an older root is dropped. */
  session: MutableRefObject<number>;
  /** Applies a summary unless it is older than the current one; returns whether it did. */
  apply: (s: GraphSummary) => boolean;
  onError: (e: unknown) => void;
}

/**
 * Follows the backend's `repo-changed` events for `root`: when refs changed, load the new
 * summary and keep the top visible commit at the same pixel offset (scroll anchor). A view at
 * the very top stays there, so new commits show up.
 */
export function useLiveRefresh(opts: Opts) {
  const latest = useRef(opts);
  latest.current = opts;
  const seq = useRef(0);
  // A new object per refresh, applied once after the render that shows the new summary.
  const [anchor, setAnchor] = useState<{ top: number } | null>(null);

  useEffect(() => {
    const refresh = () => {
      const { root, scrollRef, cache, session } = latest.current;
      const id = session.current;
      const mine = ++seq.current;
      // The anchor is taken now, before anything moves: the top row's commit and the offset into it.
      // At the very top there is none: stay at 0, so new commits appear in view.
      const top = scrollRef.current?.scrollTop ?? 0;
      const row = Math.floor(top / ROW_HEIGHT);
      const sha = top === 0 ? null : (cache.get(row)?.sha ?? null);
      const offset = top - row * ROW_HEIGHT;
      graphOpen(root)
        .then(async (s) => ({ s, row: sha === null ? null : await graphRowOf(root, sha) }))
        .then(
          ({ s, row: next }) => {
            if (id !== latest.current.session.current || mine !== seq.current) return;
            if (!latest.current.apply(s)) return;
            const el = latest.current.scrollRef.current;
            const max = Math.max(0, s.len * ROW_HEIGHT - (el?.clientHeight ?? 0));
            setAnchor({ top: next === null ? Math.min(el?.scrollTop ?? 0, max) : next * ROW_HEIGHT + offset });
          },
          (e) => id === latest.current.session.current && latest.current.onError(e),
        );
    };

    let off: (() => void) | undefined;
    let disposed = false;
    void listen<RepoChangedEvent>("repo-changed", (e) => {
      if (e.payload.refs && e.payload.root === latest.current.root) refresh();
    }).then((un) => {
      if (disposed) un();
      else off = un;
    });
    return () => {
      disposed = true;
      off?.();
    };
  }, []);

  useLayoutEffect(() => {
    const el = latest.current.scrollRef.current;
    if (el && anchor) el.scrollTop = anchor.top;
  }, [anchor]);
}

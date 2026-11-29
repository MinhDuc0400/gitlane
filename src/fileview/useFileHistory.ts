import { useCallback, useEffect, useRef, useState } from "react";
import { fileHistory } from "../api";
import type { FileCommit } from "../types";

const message = (e: unknown) => (typeof e === "string" ? e : e instanceof Error ? e.message : String(e));

interface State {
  /** The request the rows belong to: rows of another file, commit or repo are never shown. */
  key: string;
  commits: FileCommit[];
  more: boolean;
  loading: boolean;
  error: string | null;
}

const fresh = (key: string): State => ({ key, commits: [], more: false, loading: true, error: null });

/**
 * The commits that touched `path` (as of `rev`, null for HEAD), newest first, a page at a time.
 * A response whose request was superseded (another root, path or rev, or a newer call) is dropped.
 */
export function useFileHistory(root: string, path: string, rev: string | null) {
  const key = JSON.stringify([root, path, rev]);
  const [state, setState] = useState<State>(() => fresh(key));
  const seq = useRef(0);
  const latest = useRef(state);
  latest.current = state;

  useEffect(() => {
    const mine = ++seq.current;
    setState(fresh(key));
    fileHistory(root, path, rev, 0).then(
      (page) => {
        if (mine === seq.current) setState({ key, commits: page.commits, more: page.more, loading: false, error: null });
      },
      (e) => {
        if (mine === seq.current) setState({ key, commits: [], more: false, loading: false, error: message(e) });
      },
    );
    return () => {
      seq.current++;
    };
  }, [key, root, path, rev]);

  const loadMore = useCallback(() => {
    const cur = latest.current;
    if (cur.key !== key || !cur.more || cur.loading) return;
    const mine = ++seq.current;
    const next = { ...cur, loading: true, error: null };
    latest.current = next; // a second call before the next render must see it
    setState(next);
    fileHistory(root, path, rev, cur.commits.length).then(
      (page) => {
        if (mine === seq.current) setState({ key, commits: [...cur.commits, ...page.commits], more: page.more, loading: false, error: null });
      },
      (e) => {
        if (mine === seq.current) setState({ ...cur, loading: false, error: message(e) });
      },
    );
  }, [key, root, path, rev]);

  // Rows left over from the previous request are hidden until its effect has started the new one.
  const s = state.key === key ? state : fresh(key);
  return { commits: s.commits, more: s.more, loading: s.loading, error: s.error, loadMore };
}

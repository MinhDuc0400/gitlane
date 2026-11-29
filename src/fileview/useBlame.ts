import { useEffect, useRef, useState } from "react";
import { fileBlame } from "../api";
import type { Blame } from "../types";

const message = (e: unknown) => (typeof e === "string" ? e : e instanceof Error ? e.message : String(e));

interface State {
  /** The request the result belongs to: the blame of another file, commit or repo is never shown. */
  key: string;
  blame: Blame | null;
  loading: boolean;
  error: string | null;
}

const fresh = (key: string): State => ({ key, blame: null, loading: true, error: null });

/**
 * The blame of `path` as of `rev` (null: the working copy). A response whose request was
 * superseded (another root, path or rev, or an unmount) is dropped.
 */
export function useBlame(root: string, path: string, rev: string | null) {
  const key = JSON.stringify([root, path, rev]);
  const [state, setState] = useState<State>(() => fresh(key));
  const seq = useRef(0);

  useEffect(() => {
    const mine = ++seq.current;
    setState(fresh(key));
    fileBlame(root, path, rev).then(
      (blame) => {
        if (mine === seq.current) setState({ key, blame, loading: false, error: null });
      },
      (e) => {
        if (mine === seq.current) setState({ key, blame: null, loading: false, error: message(e) });
      },
    );
    return () => {
      seq.current++;
    };
  }, [key, root, path, rev]);

  // The previous request's result is hidden until this one's effect has started.
  const s = state.key === key ? state : fresh(key);
  return { blame: s.blame, loading: s.loading, error: s.error };
}

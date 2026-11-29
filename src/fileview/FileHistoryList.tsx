import { useState } from "react";
import { Avatar } from "../components/Avatar";
import { formatTime } from "../lib/formatTime";
import { showContextMenu } from "../menu";
import type { FileCommit } from "../types";
import type { FileViewState } from "./FileView";
import { useFileHistory } from "./useFileHistory";

interface Props {
  root: string;
  path: string;
  rev: string | null;
  /** Open that commit's diff of the file (`path` is the file's name in that commit). */
  onOpenDiff: (sha: string, path: string) => void;
  onShowCommit: (sha: string) => void;
  onMode: (state: FileViewState) => void;
}

const message = (e: unknown) => (typeof e === "string" ? e : e instanceof Error ? e.message : String(e));

/** The commits that touched a file, newest first; a row opens that commit's diff of it. */
export function FileHistoryList({ root, path, rev, onOpenDiff, onShowCommit, onMode }: Props) {
  const { commits, more, loading, error, loadMore } = useFileHistory(root, path, rev);
  const [menuError, setMenuError] = useState<string | null>(null);

  const menu = (c: FileCommit) => {
    setMenuError(null);
    showContextMenu([
      { label: "Show in graph", action: () => onShowCommit(c.sha) },
      { label: "Blame at this commit", action: () => onMode({ path: c.path, rev: c.sha, mode: "blame" }) },
    ]).catch((e) => setMenuError(message(e)));
  };

  const shown = error ?? menuError;
  return (
    <div className="file-history">
      {shown && (
        <div className="file-error" role="alert">
          {shown}
        </div>
      )}
      <div className="file-history-scroll" role="listbox" aria-label="File history">
        {commits.map((c) => (
          <div
            key={c.sha}
            role="option"
            aria-selected={false}
            tabIndex={0}
            className="file-row"
            onClick={() => onOpenDiff(c.sha, c.path)}
            onKeyDown={(e) => {
              if (e.key === "Enter") onOpenDiff(c.sha, c.path);
            }}
            onContextMenu={(e) => {
              e.preventDefault();
              menu(c);
            }}
          >
            <span className="file-author">
              <Avatar name={c.author} />
              <span className="file-author-name">{c.author}</span>
            </span>
            <span className="file-summary" title={c.summary}>
              {c.summary}
              {c.status === "R" && c.old_path && (
                <>
                  <span className="file-badge" role="img" aria-label={`Renamed from ${c.old_path}`}>
                    R
                  </span>
                  <span className="file-old-path">{c.old_path}</span>
                </>
              )}
            </span>
            <span className="file-date">{formatTime(c.time)}</span>
            <span className="file-sha">{c.sha.slice(0, 7)}</span>
          </div>
        ))}
        {!loading && !error && commits.length === 0 && <div className="file-empty">No history for this file.</div>}
        {loading && commits.length === 0 && <div className="file-empty">Loading…</div>}
      </div>
      {more && (
        <button className="file-more" disabled={loading} onClick={loadMore}>
          Load more
        </button>
      )}
    </div>
  );
}

import { BlameView } from "./BlameView";
import { FileHistoryList } from "./FileHistoryList";

/** What the file view shows: a file, as of a commit (null: the working copy), as history or blame. */
export interface FileViewState {
  path: string;
  rev: string | null;
  mode: "history" | "blame";
}

interface Props {
  root: string;
  state: FileViewState;
  onMode: (state: FileViewState) => void;
  onClose: () => void;
  /** Select the commit in the graph (the caller also closes the file view). */
  onShowCommit: (sha: string) => void;
  /** Open that commit's diff of the file (`path` is its name in that commit). */
  onOpenDiff: (sha: string, path: string) => void;
}

const MODES = [
  { mode: "history", label: "History" },
  { mode: "blame", label: "Blame" },
] as const;

/** The centre view of one file's history (and blame), in place of the graph. */
export function FileView({ root, state, onMode, onClose, onShowCommit, onOpenDiff }: Props) {
  return (
    <div className="fv-view">
      <div className="fv-toolbar">
        <span className="fv-path" title={state.path}>
          {state.path}
        </span>
        <span className="fv-rev">{state.rev === null ? "working copy" : `at ${state.rev.slice(0, 7)}`}</span>
        <div className="diff-modes">
          {MODES.map(({ mode, label }) => (
            <button key={mode} aria-pressed={state.mode === mode} onClick={() => onMode({ ...state, mode })}>
              {label}
            </button>
          ))}
        </div>
        <button className="diff-close" aria-label="Close file view" onClick={onClose}>
          ×
        </button>
      </div>
      {state.mode === "history" ? (
        <FileHistoryList
          root={root}
          path={state.path}
          rev={state.rev}
          onOpenDiff={onOpenDiff}
          onShowCommit={onShowCommit}
          onMode={onMode}
        />
      ) : (
        <BlameView root={root} path={state.path} rev={state.rev} onShowCommit={onShowCommit} />
      )}
    </div>
  );
}

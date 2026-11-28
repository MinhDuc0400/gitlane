import { useRef } from "react";
import { useVirtualRows } from "../lib/useVirtualRows";
import type { WipFile, WipStatus } from "../types";

const ROW_HEIGHT = 22;
const OVERSCAN = 6;
/** Rows a list shows before it scrolls. */
const MAX_VISIBLE = 10;

const LETTER: Record<WipStatus, string> = {
  Added: "A",
  Modified: "M",
  Deleted: "D",
  Renamed: "R",
  Copied: "C",
  TypeChanged: "T",
  Untracked: "U",
  Conflicted: "!",
};

interface Props {
  files: WipFile[];
  kind: "unstaged" | "staged" | "conflicted";
  selectedPath: string | null;
  onOpen: (file: WipFile) => void;
  /** The hover button on each row (Stage / Unstage). */
  onAction?: (file: WipFile) => void;
  actionLabel?: string;
  onContext: (file: WipFile) => void;
}

/**
 * One section's files; only the visible rows are in the DOM (a working copy can have 10,000).
 * Enter on a focused row runs its action (Stage / Unstage), or opens it when it has none.
 */
export function WipFileList({ files, kind, selectedPath, onOpen, onAction, actionLabel, onContext }: Props) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const { first, last, totalHeight } = useVirtualRows({
    count: files.length,
    rowHeight: ROW_HEIGHT,
    overscan: OVERSCAN,
    scrollRef,
  });

  const rows = [];
  for (let i = first; i <= last; i++) {
    const f = files[i];
    rows.push(
      <div
        key={f.path}
        className={`wip-row${f.path === selectedPath ? " selected" : ""}`}
        style={{ top: i * ROW_HEIGHT, height: ROW_HEIGHT }}
        title={f.path}
        // Focusable, so the hover button shows (focus-within) and is next in the tab order.
        tabIndex={0}
        onClick={() => onOpen(f)}
        onKeyDown={(e) => {
          // Only the row's own Enter: on the button, the browser's click already ran the action.
          if (e.key !== "Enter" || e.target !== e.currentTarget || e.nativeEvent.isComposing) return;
          e.preventDefault();
          if (onAction) onAction(f);
          else onOpen(f);
        }}
        onContextMenu={(e) => {
          e.preventDefault();
          onContext(f);
        }}
      >
        <span className={`file-status ${f.status}`}>{LETTER[f.status]}</span>
        <span className="file-path">{f.old_path ? `${f.old_path} → ${f.path}` : f.path}</span>
        {onAction && (
          <button
            className="wip-action"
            aria-label={`${actionLabel} ${f.path}`}
            onClick={(e) => {
              e.stopPropagation();
              onAction(f);
            }}
          >
            {actionLabel}
          </button>
        )}
      </div>,
    );
  }

  return (
    <div
      className={`wip-scroll ${kind}`}
      ref={scrollRef}
      style={{ height: Math.min(files.length, MAX_VISIBLE) * ROW_HEIGHT }}
    >
      <div className="file-spacer" style={{ height: totalHeight }}>
        {rows}
      </div>
    </div>
  );
}

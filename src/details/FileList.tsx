import { useRef } from "react";
import { useVirtualRows } from "../lib/useVirtualRows";
import type { FileChange, FileStatus } from "../types";

const ROW_HEIGHT = 22;
const OVERSCAN = 6;

const LETTER: Record<FileStatus, string> = {
  Added: "A",
  Modified: "M",
  Deleted: "D",
  Renamed: "R",
  Copied: "C",
  TypeChanged: "T",
};

interface Props {
  files: FileChange[];
  onOpen: (file: FileChange) => void;
  onContext: (file: FileChange) => void;
}

/** Changed files of a commit; only the visible rows are in the DOM (a commit can touch 10,000). */
export function FileList({ files, onOpen, onContext }: Props) {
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
        key={i}
        className="file-row"
        style={{ top: i * ROW_HEIGHT, height: ROW_HEIGHT }}
        title={f.path}
        onClick={() => onOpen(f)}
        onContextMenu={(e) => {
          e.preventDefault();
          onContext(f);
        }}
      >
        <span className={`file-status ${f.status}`}>{LETTER[f.status]}</span>
        <span className="file-path">{f.old_path ? `${f.old_path} → ${f.path}` : f.path}</span>
        <span className="file-stat">{f.binary ? "binary" : `+${f.additions} −${f.deletions}`}</span>
      </div>,
    );
  }

  return (
    <div className="file-scroll" ref={scrollRef}>
      <div className="file-spacer" style={{ height: totalHeight }}>
        {rows}
      </div>
    </div>
  );
}

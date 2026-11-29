import { type CSSProperties, useMemo, useRef } from "react";
import { Avatar } from "../components/Avatar";
import { formatTime } from "../lib/formatTime";
import { useVirtualRows } from "../lib/useVirtualRows";
import type { BlameChunk } from "../types";
import { shaHue } from "./blameHue";
import { maxDisplayColumns } from "./blameLayout";
import { useBlame } from "./useBlame";

const ROW_HEIGHT = 20;
const OVERSCAN = 20;

interface Props {
  root: string;
  path: string;
  /** Full commit id; null blames the working copy. */
  rev: string | null;
  /** Select the commit in the graph (the caller also closes the file view). */
  onShowCommit: (sha: string) => void;
}

/** For every line, the index of the chunk it belongs to (-1: none). */
function chunkOfLines(chunks: BlameChunk[], lineCount: number): Int32Array {
  const of = new Int32Array(lineCount).fill(-1);
  chunks.forEach((c, i) => {
    const end = Math.min(c.start - 1 + c.count, lineCount);
    for (let line = Math.max(c.start - 1, 0); line < end; line++) of[line] = i;
  });
  return of;
}

const gutterTitle = (c: BlameChunk) =>
  c.uncommitted ? "Not committed yet" : `${c.summary}\n${c.author}, ${formatTime(c.time)}\n${c.sha}`;

/**
 * Blame of one file: a row per line with a gutter (author, date and sha on the first line of each
 * commit's chunk, a coloured bar on the others) and the line's text. Rows are virtualised; lines
 * never wrap, and the whole table scrolls sideways with the gutter pinned at the left edge (every row
 * is as wide as the longest line, so the sticky gutter has room to stay pinned on short rows too).
 */
export function BlameView({ root, path, rev, onShowCommit }: Props) {
  const { blame, loading, error } = useBlame(root, path, rev);
  const scrollRef = useRef<HTMLDivElement>(null);
  const count = blame?.lines.length ?? 0;
  const chunkOf = useMemo(() => (blame ? chunkOfLines(blame.chunks, blame.lines.length) : null), [blame]);
  // Once per blame result: the table is as wide as its longest line, whichever rows are rendered.
  const cols = useMemo(() => (blame ? maxDisplayColumns(blame.lines) : 0), [blame]);
  const { first, last, totalHeight } = useVirtualRows({ count, rowHeight: ROW_HEIGHT, overscan: OVERSCAN, scrollRef });

  let notice: string | null = null;
  if (loading) notice = "Loading…";
  else if (error) notice = error;
  else if (blame?.binary) notice = "This file is binary, so blame is not shown.";
  else if (blame?.too_large) notice = "This file is larger than 5 MiB or 50,000 lines, so blame is not shown.";
  else if (blame && blame.lines.length === 0) notice = "This file is empty.";

  const rows = [];
  if (blame && chunkOf && notice === null) {
    for (let i = first; i <= last; i++) {
      const c = chunkOf[i] >= 0 ? blame.chunks[chunkOf[i]] : null;
      const head = c !== null && c.start - 1 === i;
      const hue = c && !c.uncommitted ? shaHue(c.sha) : null;
      rows.push(
        <div key={i} className={`bl-row${head ? " bl-first" : ""}`} style={{ top: i * ROW_HEIGHT, height: ROW_HEIGHT }}>
          <span className="bl-gutter" title={c ? gutterTitle(c) : undefined}>
            <span className="bl-bar" style={{ background: hue === null ? "#4a4e58" : `hsl(${hue} 55% 50%)` }} />
            {head && c && (
              <>
                {c.uncommitted ? (
                  <span className="bl-uncommitted">Uncommitted</span>
                ) : (
                  <>
                    <span className="bl-author">
                      <Avatar name={c.author} size={14} />
                      <span className="bl-author-name">{c.author}</span>
                    </span>
                    <span className="bl-date">{formatTime(c.time).slice(0, 10)}</span>
                    <button className="bl-sha" onClick={() => onShowCommit(c.sha)}>
                      {c.sha.slice(0, 7)}
                    </button>
                  </>
                )}
              </>
            )}
          </span>
          <span className="bl-code">{blame.lines[i].replace(/\r$/, "")}</span>
        </div>,
      );
    }
  }

  // The scroll container stays mounted: the virtualisation hook attaches to it once.
  return (
    <div className="bl-view">
      <div className="bl-scroll" ref={scrollRef}>
        {notice !== null ? (
          <div className={`bl-msg${error ? " bl-error" : ""}`} role={error ? "alert" : undefined}>
            {notice}
          </div>
        ) : (
          <div className="bl-spacer" style={{ height: totalHeight, "--bl-cols": cols } as CSSProperties}>
            {rows}
          </div>
        )}
      </div>
    </div>
  );
}

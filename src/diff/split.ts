import type { DiffLine, Hunk } from "../types";

export type SplitRow = { kind: "hunk"; header: string; hunk: number } | { left: DiffLine | null; right: DiffLine | null };

/**
 * Side-by-side rows. Context goes on both sides; within a hunk a run of deletions followed by
 * a run of additions is paired line by line, the shorter side padded with `null`.
 */
export function toSplitRows(hunks: Hunk[]): SplitRow[] {
  const rows: SplitRow[] = [];
  hunks.forEach((hunk, n) => {
    rows.push({ kind: "hunk", header: hunk.header, hunk: n });
    const lines = hunk.lines;
    let i = 0;
    while (i < lines.length) {
      const line = lines[i];
      if (line.kind === "Context") {
        rows.push({ left: line, right: line });
        i++;
        continue;
      }
      const dels: DiffLine[] = [];
      const adds: DiffLine[] = [];
      while (i < lines.length && lines[i].kind === "Del") dels.push(lines[i++]);
      while (i < lines.length && lines[i].kind === "Add") adds.push(lines[i++]);
      for (let k = 0; k < Math.max(dels.length, adds.length); k++) {
        rows.push({ left: dels[k] ?? null, right: adds[k] ?? null });
      }
    }
  });
  return rows;
}

const NO_EOL_NOTE = " ⏎ no newline at end of file";

// Widths are cached per line object, so re-wrapping at a new width does not rescan the text.
const widths = new WeakMap<DiffLine, number>();

/** Width of a line's code in characters, tabs advancing to the next multiple of 8. */
function textWidth(line: DiffLine): number {
  let w = widths.get(line);
  if (w !== undefined) return w;
  w = 0;
  for (const ch of line.text) w = ch === "\t" ? (Math.floor(w / 8) + 1) * 8 : w + 1;
  if (line.no_eol) w += NO_EOL_NOTE.length;
  widths.set(line, w);
  return w;
}

/**
 * Height of a split row whose code wraps at `cols` characters: the taller side's line count
 * times `rowHeight`. The cells break anywhere (`word-break: break-all`), so a monospace line
 * of width `w` takes `ceil(w / cols)` lines. `cols <= 0` (no layout yet) never wraps.
 */
export function splitRowHeight(row: SplitRow, cols: number, rowHeight: number): number {
  if ("kind" in row || cols <= 0) return rowHeight;
  const lines = (l: DiffLine | null) => (l ? Math.max(1, Math.ceil(textWidth(l) / cols)) : 1);
  return Math.max(lines(row.left), lines(row.right)) * rowHeight;
}

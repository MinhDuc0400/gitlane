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

/**
 * True for characters a monospace font draws two columns wide (or wider than one): Devanagari
 * (its fallback font is about 9.2 px against 7.2 px), Hangul Jamo, CJK (radicals to Yi, Hangul
 * syllables, compatibility ideographs and forms, the supplementary ideograph planes), the
 * full-width forms block, and emoji, including those in Miscellaneous Technical (⌛ ⏩),
 * Miscellaneous Symbols and Arrows (⭐ ⬛ ⭕) and U+1F000-1F2FF (🀄 🃏 🆎 🈁). Whole blocks are
 * counted rather than single characters: an over-count costs spare space, never clipped code.
 * Combining marks and zero-width joiners are left at one column for the same reason.
 */
export function isWide(cp: number): boolean {
  return (
    (cp >= 0x0900 && cp <= 0x097f) ||
    (cp >= 0x1100 && cp <= 0x115f) ||
    (cp >= 0x2300 && cp <= 0x23ff) ||
    (cp >= 0x2600 && cp <= 0x27bf) ||
    (cp >= 0x2b00 && cp <= 0x2bff) ||
    (cp >= 0x2e80 && cp <= 0xa4cf) ||
    (cp >= 0xac00 && cp <= 0xd7a3) ||
    (cp >= 0xf900 && cp <= 0xfaff) ||
    (cp >= 0xfe30 && cp <= 0xfe4f) ||
    (cp >= 0xff00 && cp <= 0xffef) ||
    (cp >= 0x1f000 && cp <= 0x1f2ff) ||
    (cp >= 0x1f300 && cp <= 0x1faff) ||
    (cp >= 0x20000 && cp <= 0x3fffd)
  );
}

interface Width {
  cols: number;
  tab: boolean;
}

// Widths are cached per line object, so re-wrapping at a new width does not rescan the text.
const widths = new WeakMap<DiffLine, Width>();

/** Width of a line's code in columns (tabs to the next multiple of 8, wide characters 2), and whether it has a tab. */
function textWidth(line: DiffLine): Width {
  let w = widths.get(line);
  if (w !== undefined) return w;
  let cols = 0;
  let tab = false;
  for (const ch of line.text) {
    if (ch === "\t") {
      tab = true;
      cols = (Math.floor(cols / 8) + 1) * 8;
    } else cols += isWide(ch.codePointAt(0)!) ? 2 : 1;
  }
  if (line.no_eol) cols += NO_EOL_NOTE.length;
  w = { cols, tab };
  widths.set(line, w);
  return w;
}

/** Visual lines a logical line takes at `cols` columns. */
function wrappedLines(line: DiffLine | null, cols: number): number {
  if (!line) return 1;
  const w = textWidth(line);
  const n = Math.max(1, Math.ceil(w.cols / cols));
  // Tab stops restart at each visual line after a soft wrap, so a tab on a continuation line can
  // take up to 8 columns more than counted from the line start: allow one extra line for it.
  return w.tab && n > 1 ? n + 1 : n;
}

/**
 * Height of a split row whose code wraps at `cols` characters: the taller side's line count
 * times `rowHeight`. The cells break anywhere (`word-break: break-all`), so a monospace line
 * of width `w` columns takes `ceil(w / cols)` lines (plus one when it has a tab, see wrappedLines). `cols <= 0` (no layout yet) never wraps.
 */
export function splitRowHeight(row: SplitRow, cols: number, rowHeight: number): number {
  if ("kind" in row || cols <= 0) return rowHeight;
  return Math.max(wrappedLines(row.left, cols), wrappedLines(row.right, cols)) * rowHeight;
}

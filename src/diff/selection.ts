import type { DiffLine } from "../types";

/** The changed lines picked inside one hunk; `lines` are indices into that hunk's lines, ascending. */
export interface LineSelection {
  hunk: number;
  lines: number[];
  anchor: number;
}

/**
 * The selection after a click on line `line` of hunk `hunk`. Only `Add`/`Del` lines are
 * selectable. A click toggles one line; shift extends from the anchor over the changed lines
 * between; a click in another hunk starts afresh. Nothing selected is `null`.
 */
export function toggleLine(
  sel: LineSelection | null,
  hunk: number,
  line: number,
  shift: boolean,
  lines: DiffLine[],
): LineSelection | null {
  if (lines[line]?.kind === undefined || lines[line].kind === "Context") return sel;
  const base = sel && sel.hunk === hunk ? sel : null;
  let next: number[];
  let anchor = line;
  if (shift && base) {
    const [from, to] = base.anchor <= line ? [base.anchor, line] : [line, base.anchor];
    const range: number[] = [];
    for (let i = from; i <= to; i++) if (lines[i].kind !== "Context") range.push(i);
    next = [...new Set([...base.lines, ...range])].sort((a, b) => a - b);
  } else if (base?.lines.includes(line)) {
    next = base.lines.filter((l) => l !== line);
    anchor = base.anchor;
  } else {
    next = [...(base?.lines ?? []), line].sort((a, b) => a - b);
  }
  return next.length === 0 ? null : { hunk, lines: next, anchor };
}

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

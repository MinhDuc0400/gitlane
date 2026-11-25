import type { GraphRow, RowsPage } from "../types";

/** A plain linear-history row for tests: row `i` has sha `i` in hex, padded to 40. */
export function fakeRow(i: number, extra: Partial<GraphRow> = {}): GraphRow {
  return {
    row: i,
    sha: i.toString(16).padStart(40, "0"),
    summary: `commit ${i}`,
    author: "Ann",
    time: 1_700_000_000,
    refs: [],
    is_head: false,
    lane: 0,
    color: 0,
    segments: [
      { kind: "ToNode", lane: 0, color: 0 },
      { kind: "FromNode", lane: 0, color: 0 },
    ],
    ...extra,
  };
}

export function fakePage(generation: number, start: number, count: number, len = Infinity): RowsPage {
  const rows: GraphRow[] = [];
  for (let i = start; i < Math.min(start + count, len); i++) rows.push(fakeRow(i));
  return { generation, start, rows };
}

import { expect, test } from "vitest";
import type { DiffLine, Hunk } from "../types";
import { toSplitRows } from "./split";

const line = (kind: DiffLine["kind"], text: string): DiffLine => ({
  kind,
  old_no: kind === "Add" ? null : 1,
  new_no: kind === "Del" ? null : 1,
  text,
  no_eol: false,
});

test("pairs del and add runs, pads the shorter side", () => {
  const [c1, d1, d2, a1, c2] = [
    line("Context", "c1"),
    line("Del", "d1"),
    line("Del", "d2"),
    line("Add", "a1"),
    line("Context", "c2"),
  ];
  const hunk: Hunk = { header: "@@ -1,4 +1,3 @@", old_start: 1, old_lines: 4, new_start: 1, new_lines: 3, lines: [c1, d1, d2, a1, c2] };
  expect(toSplitRows([hunk])).toEqual([
    { kind: "hunk", header: "@@ -1,4 +1,3 @@", hunk: 0 },
    { left: c1, right: c1 },
    { left: d1, right: a1 },
    { left: d2, right: null },
    { left: c2, right: c2 },
  ]);
});

test("a lone add run goes to the right and runs do not leak across hunks", () => {
  const a = line("Add", "a");
  const d = line("Del", "d");
  const h = (lines: DiffLine[]): Hunk => ({ header: "h", old_start: 1, old_lines: 1, new_start: 1, new_lines: 1, lines });
  expect(toSplitRows([h([a]), h([d])])).toEqual([
    { kind: "hunk", header: "h", hunk: 0 },
    { left: null, right: a },
    { kind: "hunk", header: "h", hunk: 1 },
    { left: d, right: null },
  ]);
});

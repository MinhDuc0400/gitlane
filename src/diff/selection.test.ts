import { expect, test } from "vitest";
import type { DiffLine } from "../types";
import { toggleLine } from "./selection";

const l = (kind: DiffLine["kind"]): DiffLine => ({ kind, old_no: null, new_no: null, text: "", no_eol: false });
const lines = [l("Context"), l("Del"), l("Add"), l("Context"), l("Add"), l("Add")];

test("a click toggles one line on and off", () => {
  const on = toggleLine(null, 0, 1, false, lines);
  expect(on).toEqual({ hunk: 0, lines: [1], anchor: 1 });
  expect(toggleLine(on, 0, 2, false, lines)?.lines).toEqual([1, 2]);
  expect(toggleLine(on, 0, 1, false, lines)).toBeNull();
});

test("shift-click selects the changed lines between the anchor and the click, skipping context", () => {
  const first = toggleLine(null, 0, 1, false, lines);
  expect(toggleLine(first, 0, 4, true, lines)?.lines).toEqual([1, 2, 4]);
  const back = toggleLine(toggleLine(null, 0, 5, false, lines), 0, 2, true, lines);
  expect(back?.lines).toEqual([2, 4, 5]);
});

test("shift-click without a selection selects just that line", () => {
  expect(toggleLine(null, 0, 2, true, lines)?.lines).toEqual([2]);
});

test("a click in another hunk starts a new selection", () => {
  const first = toggleLine(null, 0, 1, false, lines);
  expect(toggleLine(first, 1, 2, false, lines)).toEqual({ hunk: 1, lines: [2], anchor: 2 });
  expect(toggleLine(first, 1, 2, true, lines)).toEqual({ hunk: 1, lines: [2], anchor: 2 });
});

test("a context line click leaves the selection unchanged", () => {
  const first = toggleLine(null, 0, 1, false, lines);
  expect(toggleLine(first, 0, 0, false, lines)).toBe(first);
  expect(toggleLine(null, 0, 3, false, lines)).toBeNull();
});

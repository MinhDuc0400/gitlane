import { expect, test } from "vitest";
import { maxDisplayColumns } from "./blameLayout";

test("no lines: 0 columns", () => {
  expect(maxDisplayColumns([])).toBe(0);
});

test("the longest line plus one column of slack", () => {
  expect(maxDisplayColumns(["abc", "abcdef", "ab"])).toBe(7);
  expect(maxDisplayColumns([""])).toBe(1);
});

test("a trailing CR is not a column", () => {
  expect(maxDisplayColumns(["abc\r"])).toBe(4);
  expect(maxDisplayColumns(["\r"])).toBe(1);
});

test("tabs go to the next multiple of 8", () => {
  expect(maxDisplayColumns(["\t"])).toBe(9);
  expect(maxDisplayColumns(["abc\tx"])).toBe(8 + 1 + 1);
  expect(maxDisplayColumns(["abcdefgh\tx"])).toBe(16 + 1 + 1);
  expect(maxDisplayColumns(["\t\t"])).toBe(17);
});

test("wide characters count as 2 columns, other code points as 1", () => {
  expect(maxDisplayColumns(["日本語"])).toBe(7);
  expect(maxDisplayColumns(["a日b"])).toBe(5);
  expect(maxDisplayColumns(["😀"])).toBe(3); // one code point (two UTF-16 units), wide
});

test("one very long line among short ones decides", () => {
  const lines = Array.from({ length: 5_000 }, (_, i) => `line ${i}`);
  lines[1234] = "x".repeat(20_000);
  expect(maxDisplayColumns(lines)).toBe(20_001);
});

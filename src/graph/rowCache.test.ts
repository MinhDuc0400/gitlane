import { expect, test } from "vitest";
import { RowCache } from "./rowCache";
import { fakePage } from "./testRows";

test("missing_pages_cover_the_window", () => {
  const c = new RowCache();
  c.reset(1);
  expect(c.missingPages(150, 450)).toEqual([0, 1, 2]);
  c.put(fakePage(1, 200, 200));
  expect(c.missingPages(150, 450)).toEqual([0, 2]);
  expect(c.get(250)?.summary).toBe("commit 250");
  expect(c.get(150)).toBeUndefined();
});

test("empty_window_needs_no_pages", () => {
  const c = new RowCache();
  c.reset(1);
  expect(c.missingPages(0, -1)).toEqual([]);
});

test("eleven_puts_evict_the_least_recently_used", () => {
  const c = new RowCache(200, 10);
  c.reset(1);
  for (let p = 0; p < 11; p++) c.put(fakePage(1, p * 200, 200));
  expect(c.get(0)).toBeUndefined();
  for (let p = 1; p < 11; p++) expect(c.get(p * 200)?.row).toBe(p * 200);
});

test("pages_in_the_visible_window_count_as_used", () => {
  const c = new RowCache(200, 10);
  c.reset(1);
  for (let p = 0; p < 10; p++) c.put(fakePage(1, p * 200, 200));
  // Page 0 is on screen again, so page 1 is now the least recently used.
  expect(c.missingPages(0, 10)).toEqual([]);
  c.put(fakePage(1, 10 * 200, 200));
  expect(c.get(0)?.row).toBe(0);
  expect(c.get(200)).toBeUndefined();
});

test("stale_generation_pages_are_dropped", () => {
  const c = new RowCache();
  c.reset(1);
  c.put(fakePage(1, 0, 200));
  c.reset(2);
  expect(c.get(0)).toBeUndefined();
  c.put({ ...fakePage(1, 0, 200) });
  expect(c.get(0)).toBeUndefined();
  expect(c.missingPages(0, 10)).toEqual([0]);
  c.put(fakePage(2, 0, 200));
  expect(c.get(0)?.row).toBe(0);
});

import type { GraphRow, RowsPage } from "../types";

/**
 * At most `maxPages` pages of `pageSize` rows for one graph generation. Map insertion order is
 * the LRU order: `put` and `missingPages` (the pages of the visible window) mark pages as used.
 */
export class RowCache {
  private pages = new Map<number, GraphRow[]>();
  private generation = -1;

  constructor(
    readonly pageSize = 200,
    readonly maxPages = 10,
  ) {}

  get(row: number): GraphRow | undefined {
    return this.pages.get(Math.floor(row / this.pageSize))?.[row % this.pageSize];
  }

  /** Ignores pages from any generation but the current one. */
  put(page: RowsPage): void {
    if (page.generation !== this.generation) return;
    const index = Math.floor(page.start / this.pageSize);
    this.pages.delete(index);
    this.pages.set(index, page.rows);
    while (this.pages.size > this.maxPages) {
      this.pages.delete(this.pages.keys().next().value as number);
    }
  }

  /** Pages of rows `[first, last]` that are not cached; the cached ones become most recent. */
  missingPages(first: number, last: number): number[] {
    const missing: number[] = [];
    if (last < first) return missing;
    for (let p = Math.floor(first / this.pageSize); p <= Math.floor(last / this.pageSize); p++) {
      const rows = this.pages.get(p);
      if (rows) {
        this.pages.delete(p);
        this.pages.set(p, rows);
      } else {
        missing.push(p);
      }
    }
    return missing;
  }

  reset(generation: number): void {
    this.generation = generation;
    this.pages.clear();
  }
}

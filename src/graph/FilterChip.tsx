import type { GraphFilter } from "../types";

export const isFiltered = (f: GraphFilter) => f.solo.length > 0 || f.hidden.length > 0;

/** `refs/heads/main` → `main`, `refs/remotes/origin/x` → `origin/x`, `refs/tags/v1` → `v1`. */
export const shortRef = (full: string) => full.replace(/^refs\/(heads|remotes|tags)\//, "");

export function FilterChip({ filter, onClear }: { filter: GraphFilter; onClear: () => void }) {
  const parts: string[] = [];
  if (filter.solo.length > 0) parts.push(`Solo: ${filter.solo.map(shortRef).join(", ")}`);
  if (filter.hidden.length > 0) parts.push(`Hidden: ${filter.hidden.length}`);
  return (
    <div className="filter-chip" role="status" aria-label="Graph filter">
      <span title={[...filter.solo, ...filter.hidden].join("\n")}>{parts.join(" · ")}</span>
      <button onClick={onClear}>Clear</button>
    </div>
  );
}

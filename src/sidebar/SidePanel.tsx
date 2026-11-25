import { useState } from "react";
import type { GraphFilter, SidePanelData } from "../types";

interface Props {
  root: string;
  data: SidePanelData | null;
  /** The graph's current filter. */
  filter: GraphFilter;
  onJump: (sha: string) => void;
  onShowCommit: (sha: string) => void;
  onSetFilter: (filter: GraphFilter) => void;
  onOpenRepo: (path: string) => void;
}

type Key = "local" | "remote" | "tags" | "stashes" | "worktrees";

const without = (list: string[], full: string) => list.filter((f) => f !== full);

const matches = (text: string, q: string) => text.toLowerCase().includes(q);

/** A branch or tag row's Solo and Hide buttons; each toggles, and the two are exclusive. */
function RefActions({
  full,
  name,
  filter,
  onSetFilter,
}: {
  full: string;
  name: string;
  filter: GraphFilter;
  onSetFilter: (f: GraphFilter) => void;
}) {
  const solo = filter.solo.includes(full);
  const hidden = filter.hidden.includes(full);
  const click = (e: React.MouseEvent, next: GraphFilter) => {
    e.stopPropagation();
    onSetFilter(next);
  };
  return (
    <span className="sp-actions">
      <button
        aria-label={`Solo ${name}`}
        aria-pressed={solo}
        onClick={(e) =>
          click(e, { solo: solo ? without(filter.solo, full) : [...filter.solo, full], hidden: without(filter.hidden, full) })
        }
      >
        Solo
      </button>
      <button
        aria-label={`Hide ${name}`}
        aria-pressed={hidden}
        onClick={(e) =>
          click(e, { solo: without(filter.solo, full), hidden: hidden ? without(filter.hidden, full) : [...filter.hidden, full] })
        }
      >
        Hide
      </button>
    </span>
  );
}

export function SidePanel({ root, data, filter, onJump, onShowCommit, onSetFilter, onOpenRepo }: Props) {
  const [query, setQuery] = useState("");
  const [collapsed, setCollapsed] = useState<Partial<Record<Key, boolean>>>({});
  const q = query.trim().toLowerCase();

  if (!data) return <div className="sp-empty">Loading…</div>;

  const hit = (...texts: string[]) => q === "" || texts.some((t) => matches(t, q));
  const local = data.local.filter((b) => hit(b.name));
  const remote = data.remote.filter((b) => hit(b.name));
  const tags = data.tags.filter((t) => hit(t.name));
  const stashes = data.stashes.filter((s) => hit(s.name, s.message));
  const worktrees = data.worktrees.filter((w) => hit(w.path, w.branch ?? ""));

  const refClass = (full: string) =>
    `sp-row${filter.hidden.includes(full) ? " hidden-ref" : ""}${filter.solo.includes(full) ? " solo-ref" : ""}`;
  const soloMark = (full: string) =>
    filter.solo.includes(full) ? (
      <span className="sp-solo" role="img" aria-label="Soloed" title="Soloed">
        ●
      </span>
    ) : null;
  const onKey = (act: () => void) => (e: React.KeyboardEvent) => {
    if (e.target === e.currentTarget && e.key === "Enter") act();
  };

  const section = (key: Key, title: string, count: number, rows: React.ReactNode) => (
    <section className="sp-section" key={key}>
      <button className="sp-title" aria-expanded={!collapsed[key]} onClick={() => setCollapsed((c) => ({ ...c, [key]: !c[key] }))}>
        <span aria-hidden="true">{collapsed[key] ? "▸" : "▾"}</span> {title} ({count})
      </button>
      {!collapsed[key] && <div className="sp-rows">{rows}</div>}
    </section>
  );

  return (
    <div className="sp" data-root={root}>
      <input
        type="search"
        className="sp-filter"
        placeholder="Filter"
        aria-label="Filter refs"
        value={query}
        onChange={(e) => setQuery(e.target.value)}
      />
      <div className="sp-scroll">
        {section(
          "local",
          "Local",
          local.length,
          local.map((b) => (
            <div key={b.full} className={refClass(b.full)} tabIndex={0} onClick={() => onJump(b.sha)} onKeyDown={onKey(() => onJump(b.sha))}>
              {b.is_head && (
                <span className="sp-check" role="img" aria-label="Checked out">
                  ✓
                </span>
              )}
              <span className={`sp-name${b.is_head ? " head" : ""}`} title={b.upstream ? `${b.name} → ${b.upstream}` : b.name}>
                {b.name}
              </span>
              {soloMark(b.full)}
              {b.ahead > 0 && <span className="sp-track">↑{b.ahead}</span>}
              {b.behind > 0 && <span className="sp-track">↓{b.behind}</span>}
              {b.gone && <span className="sp-gone">gone</span>}
              <RefActions full={b.full} name={b.name} filter={filter} onSetFilter={onSetFilter} />
            </div>
          )),
        )}
        {section(
          "remote",
          "Remote",
          remote.length,
          remote.map((b) => (
            <div key={b.full} className={refClass(b.full)} tabIndex={0} onClick={() => onJump(b.sha)} onKeyDown={onKey(() => onJump(b.sha))}>
              <span className="sp-name" title={b.name}>
                {b.name}
              </span>
              {soloMark(b.full)}
              <RefActions full={b.full} name={b.name} filter={filter} onSetFilter={onSetFilter} />
            </div>
          )),
        )}
        {section(
          "tags",
          "Tags",
          tags.length,
          tags.map((t) => (
            <div key={t.full} className={refClass(t.full)} tabIndex={0} onClick={() => onJump(t.sha)} onKeyDown={onKey(() => onJump(t.sha))}>
              <span className="sp-name" title={t.name}>
                {t.name}
              </span>
              {soloMark(t.full)}
              <RefActions full={t.full} name={t.name} filter={filter} onSetFilter={onSetFilter} />
            </div>
          )),
        )}
        {section(
          "stashes",
          "Stashes",
          stashes.length,
          stashes.map((s) => (
            <div key={s.sha} className="sp-row" tabIndex={0} onClick={() => onShowCommit(s.sha)} onKeyDown={onKey(() => onShowCommit(s.sha))}>
              <span className="sp-name">{s.name}</span>
              <span className="sp-sub" title={s.message}>
                {s.message}
              </span>
            </div>
          )),
        )}
        {section(
          "worktrees",
          "Worktrees",
          worktrees.length,
          worktrees.map((w) => (
            <div
              key={w.path}
              className={`sp-row${w.is_current ? " current" : ""}`}
              tabIndex={0}
              title="Double-click to open as a tab"
              onDoubleClick={() => onOpenRepo(w.path)}
              onKeyDown={onKey(() => onOpenRepo(w.path))}
            >
              <span className={`sp-name${w.is_current ? " head" : ""}`}>{w.path}</span>
              {w.branch && <span className="sp-sub">{w.branch}</span>}
              {w.locked && <span className="sp-gone">locked</span>}
              {w.prunable && <span className="sp-gone">prunable</span>}
            </div>
          )),
        )}
      </div>
    </div>
  );
}

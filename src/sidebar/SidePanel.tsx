import { useEffect, useRef, useState } from "react";
import type { DragRef } from "./dropMenu";
import type { GraphFilter, LocalBranch, RemoteBranch, SidePanelData, StashEntry, TagRef } from "../types";

interface Props {
  root: string;
  data: SidePanelData | null;
  /** Why the last load failed; the panel keeps showing older data under it, if there is any. */
  error: string | null;
  onRetry: () => void;
  /** The graph's current filter. */
  filter: GraphFilter;
  onJump: (sha: string) => void;
  onShowCommit: (sha: string) => void;
  /** Resolves false when the filter could not be applied (the prop then stays as it was). */
  onSetFilter: (filter: GraphFilter) => void | Promise<boolean>;
  onOpenRepo: (path: string) => void;
  onLocalMenu: (b: LocalBranch) => void;
  onRemoteMenu: (b: RemoteBranch) => void;
  onTagMenu: (t: TagRef) => void;
  onStashMenu: (s: StashEntry) => void;
  onLocalOpen: (b: LocalBranch) => void;
  onRemoteOpen: (b: RemoteBranch) => void;
  /** A branch row was dropped on another (never on itself). */
  onBranchDrop?: (source: DragRef, target: DragRef) => void;
}

const sameRef = (a: DragRef, b: DragRef) => a.name === b.name && a.local === b.local;

type Key = "local" | "remote" | "tags" | "stashes" | "worktrees";

const without = (list: string[], full: string) => list.filter((f) => f !== full);

const matches = (text: string, q: string) => text.toLowerCase().includes(q);

/** A branch or tag row's Solo and Hide buttons; each toggles, and the two are exclusive. */
function RefActions({
  full,
  name,
  filter,
  update,
}: {
  full: string;
  name: string;
  filter: GraphFilter;
  /** Applies `change` to the latest filter, not the one this row last rendered with. */
  update: (change: (f: GraphFilter) => GraphFilter) => void;
}) {
  const solo = filter.solo.includes(full);
  const hidden = filter.hidden.includes(full);
  const click = (e: React.MouseEvent, change: (f: GraphFilter) => GraphFilter) => {
    e.stopPropagation();
    update(change);
  };
  return (
    <span className="sp-actions" onDoubleClick={(e) => e.stopPropagation()}>
      <button
        aria-label={`Solo ${name}`}
        aria-pressed={solo}
        onClick={(e) =>
          click(e, (f) => ({
            solo: f.solo.includes(full) ? without(f.solo, full) : [...f.solo, full],
            hidden: without(f.hidden, full),
          }))
        }
      >
        Solo
      </button>
      <button
        aria-label={`Hide ${name}`}
        aria-pressed={hidden}
        onClick={(e) =>
          click(e, (f) => ({
            solo: without(f.solo, full),
            hidden: f.hidden.includes(full) ? without(f.hidden, full) : [...f.hidden, full],
          }))
        }
      >
        Hide
      </button>
    </span>
  );
}

export function SidePanel({
  root,
  data,
  error,
  onRetry,
  filter,
  onJump,
  onShowCommit,
  onSetFilter,
  onOpenRepo,
  onLocalMenu,
  onRemoteMenu,
  onTagMenu,
  onStashMenu,
  onLocalOpen,
  onRemoteOpen,
  onBranchDrop,
}: Props) {
  const [query, setQuery] = useState("");
  const dragging = useRef<DragRef | null>(null);
  const [over, setOver] = useState<string | null>(null);
  // Two clicks can land before the first one's new filter comes back as the prop, so each click
  // builds on the filter the previous click produced; a new prop replaces it.
  const applied = useRef(filter);
  const latest = useRef(filter);
  useEffect(() => {
    applied.current = filter;
    latest.current = filter;
  }, [filter]);
  const update = (change: (f: GraphFilter) => GraphFilter) => {
    latest.current = change(latest.current);
    // A filter that was not applied must not be built on by the next click.
    void Promise.resolve(onSetFilter(latest.current)).then(
      (ok) => {
        if (ok === false) latest.current = applied.current;
      },
      () => {
        latest.current = applied.current;
      },
    );
  };
  const [collapsed, setCollapsed] = useState<Partial<Record<Key, boolean>>>({});
  const q = query.trim().toLowerCase();

  const problems = [...(error ? [error] : []), ...(data?.errors ?? [])];
  const problemBox =
    problems.length > 0 ? (
      <div className="sp-error" role="alert">
        {problems.map((p) => (
          <p key={p}>{p}</p>
        ))}
        <button onClick={onRetry}>Retry</button>
      </div>
    ) : null;

  if (!data) return problemBox ?? <div className="sp-empty">Loading…</div>;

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
  const menuAt = (e: React.MouseEvent, open: () => void) => {
    e.preventDefault();
    open();
  };
  const onKey = (act: () => void) => (e: React.KeyboardEvent) => {
    if (e.target === e.currentTarget && e.key === "Enter") act();
  };

  /** Drag and drop props for a branch row; `id` is the row's full ref name. */
  const dragProps = (id: string, ref: DragRef) => ({
    draggable: true,
    onDragStart: (e: React.DragEvent) => {
      dragging.current = ref;
      e.dataTransfer.effectAllowed = "move";
      e.dataTransfer.setData("text/plain", ref.name);
    },
    onDragEnd: () => {
      dragging.current = null;
      setOver(null);
    },
    onDragOver: (e: React.DragEvent) => {
      const src = dragging.current;
      if (!onBranchDrop || !src || sameRef(src, ref)) return;
      e.preventDefault();
      e.dataTransfer.dropEffect = "move";
      setOver(id);
    },
    onDragLeave: () => setOver((o) => (o === id ? null : o)),
    onDrop: (e: React.DragEvent) => {
      const src = dragging.current;
      dragging.current = null;
      setOver(null);
      if (!onBranchDrop || !src || sameRef(src, ref)) return;
      e.preventDefault();
      onBranchDrop(src, ref);
    },
  });
  const dropClass = (id: string) => (over === id ? " sp-drop" : "");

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
      {problemBox}
      <div className="sp-scroll">
        {section(
          "local",
          "Local",
          local.length,
          local.map((b) => (
            <div
              key={b.full}
              className={refClass(b.full) + dropClass(b.full)}
              {...dragProps(b.full, { name: b.name, local: true })}
              tabIndex={0}
              onClick={() => onJump(b.sha)}
              onDoubleClick={() => onLocalOpen(b)}
              onContextMenu={(e) => menuAt(e, () => onLocalMenu(b))}
              onKeyDown={onKey(() => onJump(b.sha))}
            >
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
              <RefActions full={b.full} name={b.name} filter={filter} update={update} />
            </div>
          )),
        )}
        {section(
          "remote",
          "Remote",
          remote.length,
          remote.map((b) => (
            <div
              key={b.full}
              className={refClass(b.full) + dropClass(b.full)}
              {...dragProps(b.full, { name: b.name, local: false })}
              tabIndex={0}
              onClick={() => onJump(b.sha)}
              onDoubleClick={() => onRemoteOpen(b)}
              onContextMenu={(e) => menuAt(e, () => onRemoteMenu(b))}
              onKeyDown={onKey(() => onJump(b.sha))}
            >
              <span className="sp-name" title={b.name}>
                {b.name}
              </span>
              {soloMark(b.full)}
              <RefActions full={b.full} name={b.name} filter={filter} update={update} />
            </div>
          )),
        )}
        {section(
          "tags",
          "Tags",
          tags.length,
          tags.map((t) => (
            <div
              key={t.full}
              className={refClass(t.full)}
              tabIndex={0}
              onClick={() => onJump(t.sha)}
              onContextMenu={(e) => menuAt(e, () => onTagMenu(t))}
              onKeyDown={onKey(() => onJump(t.sha))}
            >
              <span className="sp-name" title={t.name}>
                {t.name}
              </span>
              {soloMark(t.full)}
              <RefActions full={t.full} name={t.name} filter={filter} update={update} />
            </div>
          )),
        )}
        {section(
          "stashes",
          "Stashes",
          stashes.length,
          stashes.map((s) => (
            <div
              key={s.sha}
              className="sp-row"
              tabIndex={0}
              onClick={() => onShowCommit(s.sha)}
              onContextMenu={(e) => menuAt(e, () => onStashMenu(s))}
              onKeyDown={onKey(() => onShowCommit(s.sha))}
            >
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

import { useEffect, useRef, useState } from "react";
import { formatKey, keyOf } from "../keys/actions";
import { type BranchNode, countBranches, groupBranches } from "./branchTree";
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
  /** Hides the panel; the app then shows the narrow strip. */
  onCollapse?: () => void;
}

const sameRef = (a: DragRef, b: DragRef) => a.name === b.name && a.local === b.local;

type Key = "local" | "remote" | "tags" | "stashes" | "worktrees";

const without = (list: string[], full: string) => list.filter((f) => f !== full);

const FOLDER_KEY = "gitlane.sidebar.folders";

/** Folders the user closed, by path; anything not listed is open. */
function loadClosed(): Record<string, boolean> {
  try {
    const raw = localStorage.getItem(FOLDER_KEY);
    const v: unknown = raw ? JSON.parse(raw) : null;
    return v && typeof v === "object" && !Array.isArray(v) ? (v as Record<string, boolean>) : {};
  } catch {
    return {};
  }
}

function saveClosed(closed: Record<string, boolean>) {
  try {
    localStorage.setItem(FOLDER_KEY, JSON.stringify(closed));
  } catch {
    // The state just is not remembered.
  }
}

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
  onCollapse,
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
  const [closed, setClosed] = useState(loadClosed);
  const toggleFolder = (id: string) => {
    // While a filter is typed every folder shows open, so a click would only change hidden state.
    if (query.trim() !== "") return;
    setClosed((c) => {
      const next = { ...c };
      if (next[id]) delete next[id];
      else next[id] = true;
      saveClosed(next);
      return next;
    });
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
  const localByName = new Map(local.map((b) => [b.name, b]));
  // Remote names read `origin/feature/x`: the remote is the first folder, and the rest groups on "/".
  const remoteByName = new Map(remote.map((b) => [b.name, b]));
  const remoteRemotes: [string, RemoteBranch[]][] = [];
  for (const b of remote) {
    const group = remoteRemotes.find(([name]) => name === b.remote);
    if (group) group[1].push(b);
    else remoteRemotes.push([b.remote, [b]]);
  }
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

  /**
   * A folder's saved-state key: the section (`local` or `remote`), then this repo's root, then the
   * folder's path, so one repo's closed folders never close another's.
   */
  const folderKey = (section: "local" | "remote", path: string) => `${section}:${root}\u0000${path}`;
  /**
   * Folder rows and their children. `keyOf` turns a folder path into its saved-state key, which
   * keeps the Local and Remote folders apart. While a filter is typed every folder shows, so a
   * match is never hidden in a closed one.
   */
  const tree = (
    nodes: BranchNode[],
    keyOf: (path: string) => string,
    leaf: (full: string, name: string) => React.ReactNode,
    depth = 0,
  ): React.ReactNode =>
    nodes.map((n) => {
      if (n.kind === "branch") return leaf(n.full, n.name);
      return folderRow(keyOf(n.path), n.name, countBranches(n), depth, tree(n.children, keyOf, leaf, depth + 1));
    });
  const folderRow = (id: string, name: string, count: number, depth: number, children: React.ReactNode) => {
    const open = q !== "" || !closed[id];
    return (
      <div className="sp-folder" key={`folder:${id}`} style={depth > 0 ? { paddingLeft: 12 } : undefined}>
        <button
          className="sp-folder-title"
          aria-expanded={open}
          onClick={() => toggleFolder(id)}
          onKeyDown={(e) => {
            if (e.key === "Enter" || e.key === " ") {
              e.preventDefault();
              toggleFolder(id);
            }
          }}
          onKeyUp={(e) => {
            if (e.key === " ") e.preventDefault();
          }}
        >
          <span aria-hidden="true">{open ? "▾" : "▸"}</span> {name} ({count})
        </button>
        {open && children}
      </div>
    );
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
      <div className="sp-head">
        <input
          type="search"
          className="sp-filter"
          placeholder="Filter"
          aria-label="Filter refs"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
        />
        {onCollapse && (
          <button
            className="sp-collapse"
            data-side-toggle
            aria-label="Hide side panel"
            title={`Hide side panel (${formatKey(keyOf("toggleSidebar"))})`}
            onClick={onCollapse}
          >
            <span aria-hidden="true">«</span>
          </button>
        )}
      </div>
      {problemBox}
      <div className="sp-scroll">
        {section(
          "local",
          "Local",
          local.length,
          tree(groupBranches(local.map((b) => b.name)), (path) => folderKey("local", path), (full, leafName) => {
            const b = localByName.get(full)!;
            return (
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
                  {leafName}
                </span>
                {soloMark(b.full)}
                {b.ahead > 0 && <span className="sp-track">↑{b.ahead}</span>}
                {b.behind > 0 && <span className="sp-track">↓{b.behind}</span>}
                {b.gone && <span className="sp-gone">gone</span>}
                <RefActions full={b.full} name={b.name} filter={filter} update={update} />
              </div>
            );
          }),
        )}
        {section(
          "remote",
          "Remote",
          remote.length,
          remoteRemotes.map(([name, branches]) =>
            folderRow(
              folderKey("remote", name),
              name,
              branches.length,
              0,
              tree(
                groupBranches(branches.map((b) => b.name.slice(name.length + 1))),
                (path) => folderKey("remote", `${name}\u0000${path}`),
                (full, leafName) => {
                  const b = remoteByName.get(`${name}/${full}`)!;
                  return (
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
                        {leafName}
                      </span>
                      {soloMark(b.full)}
                      <RefActions full={b.full} name={b.name} filter={filter} update={update} />
                    </div>
                  );
                },
                1,
              ),
            ),
          ),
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

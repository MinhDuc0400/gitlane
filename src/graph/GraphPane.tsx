import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { graphFind, graphOpen, graphRowOf, graphRows, graphSetFilter, reportPerf } from "../api";
import { useVirtualRows } from "../lib/useVirtualRows";
import { showContextMenu, type MenuEntry } from "../menu";
import type { GraphFilter, GraphRow, GraphSummary } from "../types";
import { FilterChip, isFiltered } from "./FilterChip";
import { FindBar, isMatch } from "./FindBar";
import { ROW_HEIGHT, graphColumnWidth, paintViewport } from "./lanes";
import { RefPills } from "./RefPill";
import { RowCache } from "./rowCache";
import { useLiveRefresh } from "./useLiveRefresh";

const OVERSCAN = 10;

interface Props {
  root: string;
  selectedSha: string | null;
  /** `null`: the commit the graph had selected is gone (after a refresh or a filter change). */
  onSelect: (sha: string | null) => void;
  /** Scroll to and select this commit whenever `nonce` changes. */
  jumpTo: { sha: string; nonce: number } | null;
  /** The jump target is not in the current view (e.g. hidden by the filter). */
  onJumpMissing: (sha: string) => void;
  /** A summary produced outside the pane (the side panel changed the filter); applied once per object. */
  pushed?: { root: string; summary: GraphSummary } | null;
  /** The graph's filter after every summary the pane applies, so the parent can mirror it. */
  onFilterChange?: (filter: GraphFilter) => void;
  /** The working-copy row pinned above the list; absent when there is no working copy to show. */
  wip?: { label: string; selected: boolean; onSelect: () => void } | null;
  /** False while something covers the graph (a diff): ⌘F must not open the hidden find bar. Default true. */
  shortcuts?: boolean;
  /** The right-click menu of a commit row. Default: `Copy commit SHA`. */
  rowMenu?: (row: GraphRow) => MenuEntry[] | Promise<MenuEntry[]>;
}

const message = (e: unknown) => (typeof e === "string" ? e : e instanceof Error ? e.message : String(e));
const pad = (n: number) => String(n).padStart(2, "0");

/** Local time as `YYYY-MM-DD HH:mm`. */
export function formatTime(unix: number): string {
  const d = new Date(unix * 1000);
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

export function GraphPane({ root, selectedSha, onSelect, jumpTo, onJumpMissing, pushed = null, onFilterChange, wip = null, shortcuts = true, rowMenu }: Props) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const findInput = useRef<HTMLInputElement>(null);
  const [cache] = useState(() => new RowCache());
  const [summary, setSummary] = useState<GraphSummary | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [, setPagesLanded] = useState(0);
  const [selRow, setSelRow] = useState<number | null>(null);
  /** A selected row whose page is not cached yet; `onSelect` fires once it lands. */
  const [pendingRow, setPendingRow] = useState<number | null>(null);
  const [findOpen, setFindOpen] = useState(false);
  const [matches, setMatches] = useState<number[] | null>(null);
  const [matchIdx, setMatchIdx] = useState(0);
  // A new object per request, so even re-selecting the selected row renders and scrolls.
  const [scrollReq, setScrollReq] = useState<{ row: number; center: boolean } | null>(null);

  // Async replies check these instead of closed-over state.
  const session = useRef(0);
  const opened = useRef<Promise<unknown>>(Promise.resolve());
  const summaryRef = useRef<GraphSummary | null>(null);
  const inflight = useRef(new Set<number>());
  const resyncing = useRef(false);
  const findSeq = useRef(0);
  /** The find bar's state as the async code needs it: re-run the query after a refresh. */
  const findState = useRef({ open: false, query: "" });
  /** The scroll request already applied; a request is applied exactly once. */
  const scrolled = useRef<object | null>(null);
  /** The sha the graph itself last selected (as opposed to a selection made outside it). */
  const ownSha = useRef<string | null>(null);
  const perf = useRef({ t0: 0, done: true });
  const frame = useRef(0);
  const perfFrame = useRef(0);
  const latest = useRef({ root, onSelect, onJumpMissing, selectedSha, onFilterChange });
  latest.current = { root, onSelect, onJumpMissing, selectedSha, onFilterChange };

  const { first, last, totalHeight } = useVirtualRows({
    count: summary?.len ?? 0,
    rowHeight: ROW_HEIGHT,
    overscan: OVERSCAN,
    scrollRef,
  });

  const emitSelect = useCallback((sha: string) => {
    ownSha.current = sha;
    latest.current.onSelect(sha);
  }, []);

  // A summary older than the current one (a late reply) is ignored; returns whether it applied.
  const apply = useCallback(
    (s: GraphSummary) => {
      const prev = summaryRef.current;
      if (prev && s.generation < prev.generation) return false;
      summaryRef.current = s;
      if (prev?.generation !== s.generation) {
        cache.reset(s.generation);
        setPendingRow(null); // its row number belongs to the old generation
        // Row numbers change with the generation: find the selected commit again.
        const sha = latest.current.selectedSha;
        if (prev && sha) {
          const id = session.current;
          graphRowOf(root, sha).then(
            (r) => {
              // Dropped if the user selected something else, or a newer summary arrived.
              if (id !== session.current || latest.current.selectedSha !== sha) return;
              if (summaryRef.current?.generation !== s.generation) return;
              setSelRow(r);
              if (r === null && ownSha.current === sha) latest.current.onSelect(null);
            },
            () => {},
          );
        }
        setMatches(null);
        // Row numbers changed: find again with the last query; keep the match position.
        const { open, query } = findState.current;
        if (open && query.trim()) {
          const fid = ++findSeq.current;
          graphFind(root, query).then(
            (res) => {
              if (fid !== findSeq.current || res.generation !== summaryRef.current?.generation) return;
              setMatches(res.rows);
              setMatchIdx((i) => Math.max(0, Math.min(i, res.rows.length - 1)));
            },
            (e) => fid === findSeq.current && setError(message(e)),
          );
        }
      }
      latest.current.onFilterChange?.(s.filter);
      setSummary(s);
      return true;
    },
    [cache, root],
  );

  // Open (or re-open on a root change) and start the first-paint clock.
  useEffect(() => {
    const id = ++session.current;
    cache.reset(-1);
    summaryRef.current = null;
    inflight.current = new Set();
    setSummary(null);
    setError(null);
    setSelRow(null);
    setPendingRow(null);
    setMatches(null);
    findState.current.query = "";
    setScrollReq(null);
    if (scrollRef.current) scrollRef.current.scrollTop = 0;
    perf.current = { t0: performance.now(), done: false };
    opened.current = graphOpen(root).then(
      (s) => id === session.current && apply(s),
      (e) => id === session.current && setError(message(e)),
    );
    return () => {
      session.current++;
    };
  }, [root, cache, apply]);

  // The side panel changed the filter: take its summary (only for this repo, once per object).
  useEffect(() => {
    if (pushed && pushed.root === root) apply(pushed.summary);
  }, [pushed, root, apply]);

  const resync = useCallback(() => {
    if (resyncing.current) return;
    resyncing.current = true;
    const id = session.current;
    graphOpen(root)
      .then(
        (s) => id === session.current && apply(s),
        (e) => id === session.current && setError(message(e)),
      )
      .finally(() => (resyncing.current = false));
  }, [root, apply]);

  useLiveRefresh({ root, scrollRef, cache, session, apply, onError: (e) => setError(message(e)) });

  // Request the pages of the visible window (and of a pending selection), one request per page.
  useEffect(() => {
    if (!summary || summary.len === 0) return;
    const id = session.current;
    const set = inflight.current;
    const wanted = cache.missingPages(first, last);
    if (pendingRow !== null) wanted.push(...cache.missingPages(pendingRow, pendingRow));
    for (const p of new Set(wanted)) {
      if (set.has(p)) continue;
      set.add(p);
      graphRows(root, p * cache.pageSize, cache.pageSize).then(
        (page) => {
          set.delete(p);
          if (id !== session.current) return;
          const cur = summaryRef.current;
          if (cur && page.generation > cur.generation) return resync();
          cache.put(page); // dropped if stale; the re-render below requests it again
          setPagesLanded((n) => n + 1);
        },
        (e) => {
          set.delete(p);
          if (id === session.current) setError(message(e));
        },
      );
    }
  });

  // A pending selection resolves as soon as its row is cached.
  useEffect(() => {
    if (pendingRow === null) return;
    const row = cache.get(pendingRow);
    if (row) {
      setPendingRow(null);
      emitSelect(row.sha);
    }
  });

  useEffect(() => {
    if (selectedSha === null) setSelRow(null);
  }, [selectedSha]);

  const select = useCallback(
    (r: number, center = false, knownSha?: string) => {
      const s = summaryRef.current;
      if (!s || r < 0 || r >= s.len) return;
      setSelRow(r);
      setScrollReq({ row: r, center });
      const sha = knownSha ?? cache.get(r)?.sha;
      if (sha) {
        setPendingRow(null);
        emitSelect(sha);
      } else {
        setPendingRow(r);
      }
    },
    [cache, emitSelect],
  );

  // Jump: select the commit if the view shows it, otherwise tell the parent. Keyed on the
  // request only, so a root change does not replay an old jump in the new repo.
  const jumpNonce = jumpTo?.nonce;
  const jumpSha = jumpTo?.sha;
  useEffect(() => {
    if (jumpSha === undefined) return;
    const id = session.current;
    opened.current
      .then(() => graphRowOf(latest.current.root, jumpSha))
      .then(
        (r) => {
          if (id !== session.current) return;
          if (r === null) latest.current.onJumpMissing(jumpSha);
          else select(r, true, jumpSha);
        },
        (e) => id === session.current && setError(message(e)),
      );
  }, [jumpNonce, jumpSha, select]);

  // Scroll a newly selected row into view once the spacer has its height. Runs only when a
  // request (or the summary) changes, and never applies the same request twice.
  useLayoutEffect(() => {
    const el = scrollRef.current;
    const req = scrollReq;
    if (!el || !req || !summary || scrolled.current === req) return;
    scrolled.current = req;
    const top = req.row * ROW_HEIGHT;
    const h = el.clientHeight;
    if (top >= el.scrollTop && top + ROW_HEIGHT <= el.scrollTop + h) return;
    if (req.center) el.scrollTop = Math.max(0, top - (h - ROW_HEIGHT) / 2);
    else el.scrollTop = top < el.scrollTop ? top : top + ROW_HEIGHT - h;
  }, [scrollReq, summary]);

  // Lanes: one canvas the size of the viewport's graph column, drawn in an animation frame.
  const drawNow = useCallback(() => {
    const el = scrollRef.current;
    const canvas = canvasRef.current;
    const s = summaryRef.current;
    if (!el || !canvas || !s) return;
    const drawn = paintViewport(canvas, {
      width: graphColumnWidth(s.width),
      height: el.clientHeight,
      scrollTop: el.scrollTop,
      len: s.len,
      rowAt: (r) => cache.get(r),
    });
    if (drawn > 0 && !perf.current.done) {
      // Rows and lanes are on screen after this frame; report in the next one.
      perf.current.done = true;
      const { t0 } = perf.current;
      perfFrame.current = requestAnimationFrame(
        () => void reportPerf("first_paint", performance.now() - t0).catch(() => {}),
      );
    }
  }, [cache]);

  const scheduleDraw = useCallback(() => {
    if (frame.current) return;
    frame.current = requestAnimationFrame(() => {
      frame.current = 0;
      drawNow();
    });
  }, [drawNow]);

  useEffect(() => scheduleDraw());

  useEffect(() => {
    const el = scrollRef.current;
    el?.addEventListener("scroll", scheduleDraw, { passive: true });
    const ro = el && typeof ResizeObserver !== "undefined" ? new ResizeObserver(scheduleDraw) : null;
    if (el) ro?.observe(el);
    return () => {
      el?.removeEventListener("scroll", scheduleDraw);
      ro?.disconnect();
      cancelAnimationFrame(frame.current);
      cancelAnimationFrame(perfFrame.current);
      frame.current = 0;
    };
  }, [scheduleDraw]);

  // Find: ⌘F opens the bar (or refocuses it) while the graph is the visible pane.
  const shortcutsRef = useRef(shortcuts);
  shortcutsRef.current = shortcuts;
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!shortcutsRef.current) return;
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "f") {
        e.preventDefault();
        findState.current.open = true;
        setFindOpen(true);
        findInput.current?.focus();
        findInput.current?.select();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const onSearch = (query: string) => {
    const id = ++findSeq.current;
    findState.current.query = query;
    if (!query.trim()) return setMatches(null);
    graphFind(root, query).then(
      (res) => {
        if (id !== findSeq.current || res.generation !== summaryRef.current?.generation) return;
        setMatches(res.rows);
        setMatchIdx(0);
        if (res.rows.length > 0) select(res.rows[0], true);
      },
      (e) => id === findSeq.current && setError(message(e)),
    );
  };

  const step = (delta: number) => {
    if (!matches || matches.length === 0) return;
    const i = (matchIdx + delta + matches.length) % matches.length;
    setMatchIdx(i);
    select(matches[i], true);
  };

  const closeFind = () => {
    findSeq.current++;
    findState.current = { open: false, query: "" };
    setFindOpen(false);
    setMatches(null);
    scrollRef.current?.focus();
  };

  const clearFilter = () => {
    const id = session.current;
    graphSetFilter(root, { solo: [], hidden: [] }).then(
      (s) => id === session.current && apply(s),
      (e) => id === session.current && setError(message(e)),
    );
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    e.preventDefault();
    const len = summaryRef.current?.len ?? 0;
    if (len === 0) return;
    const next = selRow === null ? 0 : selRow + (e.key === "ArrowDown" ? 1 : -1);
    select(Math.max(0, Math.min(len - 1, next)));
  };

  const onRowMenu = (e: React.MouseEvent, row: GraphRow) => {
    e.preventDefault();
    // The menu may need a query first (rewrite availability), so it can arrive late.
    Promise.resolve(
      rowMenu
        ? rowMenu(row)
        : [{ label: "Copy commit SHA", action: () => void writeText(row.sha).catch((err) => setError(message(err))) }],
    )
      .then(showContextMenu)
      .catch((err) => setError(message(err)));
  };

  const status = matches === null ? "" : matches.length === 0 ? "No matches" : `${matchIdx + 1} of ${matches.length}`;
  const graphWidth = graphColumnWidth(summary?.width ?? 0);
  const filtered = summary !== null && isFiltered(summary.filter);

  const items = [];
  for (let r = first; r <= last; r++) {
    const row = cache.get(r);
    const selected = r === selRow;
    if (!row) {
      items.push(<div key={r} role="option" aria-selected={selected} className="graph-row loading" style={{ top: r * ROW_HEIGHT }} />);
      continue;
    }
    const match = matches !== null && isMatch(matches, r);
    items.push(
      <div
        key={r}
        role="option"
        aria-selected={selected}
        className={`graph-row${selected ? " selected" : ""}${match ? " match" : ""}${row.is_head ? " head" : ""}`}
        style={{ top: r * ROW_HEIGHT }}
        onClick={() => select(r)}
        onContextMenu={(e) => onRowMenu(e, row)}
      >
        <span className="c-refs">
          <RefPills refs={row.refs} />
        </span>
        <span className="c-graph" />
        <span className="c-summary" title={row.summary}>
          {row.summary}
        </span>
        <span className="c-author">{row.author}</span>
        <span className="c-date">{formatTime(row.time)}</span>
        <span className="c-sha">{row.sha.slice(0, 7)}</span>
      </div>,
    );
  }

  return (
    <section className="graph-pane" aria-label="Commit graph">
      {error && (
        <div className="graph-error" role="alert">
          {error}
        </div>
      )}
      {findOpen && (
        <FindBar
          inputRef={findInput}
          status={status}
          onSearch={onSearch}
          onNext={() => step(1)}
          onPrev={() => step(-1)}
          onClose={closeFind}
        />
      )}
      {filtered && summary.len > 0 && <FilterChip filter={summary.filter} onClear={clearFilter} />}
      {wip && (
        <div
          className={`wip-row-pinned${wip.selected ? " selected" : ""}`}
          role="button"
          tabIndex={0}
          aria-pressed={wip.selected}
          onClick={wip.onSelect}
          onKeyDown={(e) => {
            if (e.key === "Enter" || e.key === " ") {
              e.preventDefault();
              wip.onSelect();
            }
          }}
        >
          <span className="wip-node" aria-hidden="true" />
          <span className="pill wip">WIP</span>
          <span className="wip-label">{wip.label}</span>
        </div>
      )}
      <div className="graph-viewport">
        <div
          ref={scrollRef}
          className="graph-scroll"
          role="listbox"
          aria-label="Commits"
          tabIndex={0}
          onKeyDown={onKeyDown}
          style={{ "--graph-w": `${graphWidth}px` } as React.CSSProperties}
        >
          <div className="graph-spacer" style={{ height: totalHeight }}>
            {items}
          </div>
        </div>
        <canvas ref={canvasRef} className="graph-lanes" aria-hidden="true" />
        {summary?.len === 0 && (
          <div className="graph-empty">
            {filtered ? (
              <>
                <p>No commits match the current filter</p>
                <FilterChip filter={summary.filter} onClear={clearFilter} />
              </>
            ) : (
              <p>No commits yet</p>
            )}
          </div>
        )}
      </div>
    </section>
  );
}

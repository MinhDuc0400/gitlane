import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { fileDiff, workingDiff } from "../api";
import { confirmAction } from "../dialogs/confirm";
import { rowAt, useVirtualRows } from "../lib/useVirtualRows";
import type { RunOp } from "../ops/useOps";
import type { DiffLine, FileChange, FileDiff, PatchAction, WipFile, WorkingDiff } from "../types";
import { toggleLine, type LineSelection } from "./selection";
import { splitRowHeight, toSplitRows, type SplitRow } from "./split";

const ROW_HEIGHT = 18;
const OVERSCAN = 20;
const MODE_KEY = "gitlane.diff.mode";
const WS_KEY = "gitlane.diff.ignoreWhitespace";

type Mode = "unified" | "split";
type UnifiedRow = { kind: "hunk"; header: string; hunk: number } | { line: DiffLine; hunk: number; index: number };

export type DiffSource =
  | { kind: "commit"; sha: string; /** 1-based parent, or null for the first parent. */ parent: number | null; file: FileChange }
  | { kind: "wip"; file: WipFile; staged: boolean };

interface Props {
  root: string;
  source: DiffSource;
  onClose: () => void;
  /** Runs the hunk and line ops of a working-copy diff; without it the diff is read-only. */
  run?: RunOp;
  /** Reload the diff (keeping the scroll position) whenever this changes. */
  reloadKey?: number;
  /** Start with "Load anyway" already chosen (the perf hook opens a huge diff this way). */
  initialForce?: boolean;
  /** Called each time a diff has loaded. */
  onLoaded?: () => void;
}

const NO_HASH = "Hunk staging isn't available for this file";
const NO_HASH_WS = "Turn off Ignore whitespace to stage hunks or lines";
const NO_EOL_HUNK = "This hunk changes the end of the file; stage the whole hunk";
/**
 * Pixels of a split half that are not code, matching App.css (content-box sizing): the line
 * number `.diff-no` (48 width + 8 right padding), the right cell's divider `border-left` (1)
 * and the sign `.diff-sign` (14). `split_chrome_matches_css` checks it against App.css.
 */
export const SPLIT_CHROME_PX = 48 + 8 + 1 + 14;
/** Characters in the probe that measures the monospace character width. */
const PROBE_CHARS = 64;

const message = (e: unknown) => (typeof e === "string" ? e : e instanceof Error ? e.message : String(e));

function read(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function write(key: string, value: string) {
  try {
    localStorage.setItem(key, value);
  } catch {
    /* storage unavailable: the choice just is not remembered */
  }
}

const KIND_CLASS = { Context: "ctx", Add: "add", Del: "del" } as const;
const SIGN = { Context: " ", Add: "+", Del: "-" } as const;

function Code({ line, wrap = false }: { line: DiffLine; wrap?: boolean }) {
  return (
    <span className={wrap ? "diff-text wrap" : "diff-text"}>
      <span className="diff-sign">{SIGN[line.kind]}</span>
      {line.text}
      {line.no_eol && <span className="diff-noeol"> ⏎ no newline at end of file</span>}
    </span>
  );
}

function Cell({ line, side }: { line: DiffLine | null; side: "left" | "right" }) {
  if (!line) return <div className={`diff-cell ${side} empty`} />;
  const no = side === "left" ? line.old_no : line.new_no;
  return (
    <div className={`diff-cell ${side} ${KIND_CLASS[line.kind]}`}>
      <span className="diff-no">{no ?? ""}</span>
      <Code line={line} wrap />
    </div>
  );
}

const plural = (n: number) => `${n} ${n === 1 ? "line" : "lines"}`;

/**
 * Characters of code that fit on one line of a split half, from the pane's width and the
 * probe's character width; 0 while either is unknown (no layout), which means no wrapping.
 * The sign is subtracted from every line, not only the first, so the estimate never runs
 * short: a row can end with spare space but its code is never clipped.
 */
function splitCols(scroll: HTMLElement | null, probe: HTMLElement | null): number {
  const charPx = (probe?.getBoundingClientRect().width ?? 0) / PROBE_CHARS;
  const half = (scroll?.clientWidth ?? 0) / 2;
  if (charPx <= 0 || half <= 0) return 0;
  return Math.max(1, Math.floor((half - SPLIT_CHROME_PX) / charPx));
}

export function DiffView({ root, source, onClose, run, reloadKey = 0, initialForce = false, onLoaded }: Props) {
  const { file } = source;
  const wip = source.kind === "wip";
  const staged = source.kind === "wip" && source.staged;
  const untracked = source.kind === "wip" && source.file.status === "Untracked";
  const sha = source.kind === "commit" ? source.sha : null;
  const parent = source.kind === "commit" ? source.parent : null;
  const [mode, setMode] = useState<Mode>(() => (read(MODE_KEY) === "split" ? "split" : "unified"));
  const [ignoreWs, setIgnoreWs] = useState(() => read(WS_KEY) === "1");
  const [force, setForce] = useState(initialForce);
  const [diff, setDiff] = useState<(FileDiff & { hash?: string | null }) | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [selection, setSelection] = useState<LineSelection | null>(null);
  const [acting, setActing] = useState(false);
  // Bumped after every hunk or line action, so the diff shows what is left.
  const [reloads, setReloads] = useState(0);
  const scrollRef = useRef<HTMLDivElement>(null);
  const probeRef = useRef<HTMLSpanElement>(null);
  // Characters per line of a split half; it changes with the pane's width.
  const [cols, setCols] = useState(0);

  const onLoadedRef = useRef(onLoaded);
  onLoadedRef.current = onLoaded;

  // Another file, side or option clears the view; a reload for the same one keeps it (and its scroll).
  const identity = JSON.stringify([root, sha, parent, wip, staged, untracked, file.path, file.old_path, ignoreWs, force]);
  const shown = useRef({ identity: "", hash: null as string | null | undefined });
  useEffect(() => {
    let live = true;
    if (shown.current.identity !== identity) {
      shown.current = { identity, hash: undefined };
      setDiff(null);
      setSelection(null);
    }
    setError(null);
    const load: Promise<FileDiff & { hash?: string | null }> =
      source.kind === "wip"
        ? workingDiff(root, file.path, file.old_path, staged, untracked, ignoreWs, force)
        : fileDiff(root, source.sha, source.parent, file.path, file.old_path, ignoreWs, force);
    load.then(
      (d) => {
        if (!live) return;
        // The file changed under the selection: the line numbers no longer mean the same lines.
        if (shown.current.hash !== d.hash) setSelection(null);
        shown.current.hash = d.hash;
        setDiff(d);
        onLoadedRef.current?.();
      },
      (e) => live && setError(message(e)),
    );
    return () => {
      live = false;
    };
    // `source` is covered by `identity`; a reload re-runs the same request.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [identity, reloadKey, reloads]);

  const unified = useMemo<UnifiedRow[]>(
    () =>
      diff
        ? diff.hunks.flatMap((h, hunk) => [
            { kind: "hunk" as const, header: h.header, hunk },
            ...h.lines.map((line, index) => ({ line, hunk, index })),
          ])
        : [],
    [diff],
  );
  const splitRows = useMemo<SplitRow[]>(() => (diff && mode === "split" ? toSplitRows(diff.hunks) : []), [diff, mode]);
  const count = mode === "split" ? splitRows.length : unified.length;

  // Split rows wrap their code, so each is as tall as its wrapped line count; unified rows stay fixed.
  useLayoutEffect(() => {
    if (mode !== "split") return;
    const measure = () => setCols(splitCols(scrollRef.current, probeRef.current));
    measure();
    const ro = typeof ResizeObserver === "undefined" || !scrollRef.current ? null : new ResizeObserver(measure);
    ro?.observe(scrollRef.current!);
    return () => ro?.disconnect();
  }, [mode]);
  const offsets = useMemo(() => {
    if (mode !== "split") return undefined;
    const o = new Array<number>(splitRows.length + 1);
    o[0] = 0;
    splitRows.forEach((r, i) => (o[i + 1] = o[i] + splitRowHeight(r, cols, ROW_HEIGHT)));
    return o;
  }, [mode, splitRows, cols]);

  // When the heights change (a resize re-wraps the rows), keep the row at the top of the pane
  // where it was, at the same depth into it, instead of letting the content slide under it.
  const shownOffsets = useRef(offsets);
  useLayoutEffect(() => {
    const before = shownOffsets.current;
    shownOffsets.current = offsets;
    const el = scrollRef.current;
    if (!el || !before || !offsets || before === offsets || el.scrollTop <= 0) return;
    const row = Math.min(rowAt(before, el.scrollTop), offsets.length - 2);
    if (row < 0) return;
    const into = Math.min(el.scrollTop - before[row], offsets[row + 1] - offsets[row] - 1);
    el.scrollTop = offsets[row] + Math.max(0, into);
  }, [offsets]);

  const { first, last, totalHeight } = useVirtualRows({ count, rowHeight: ROW_HEIGHT, overscan: OVERSCAN, scrollRef, offsets });

  // Hunk and line actions exist for working-copy diffs that were given a way to run ops.
  const hash = diff && "hash" in diff ? diff.hash : undefined;
  const actions = wip && run !== undefined && hash !== undefined;
  const lockedTitle = hash === null ? (ignoreWs ? NO_HASH_WS : NO_HASH) : undefined;

  const act = async (action: PatchAction, hunk: number, lines: number[] | null) => {
    if (!run || !hash || acting) return;
    if (action === "Discard") {
      const ok = await confirmAction(
        lines ? `Discard ${plural(lines.length).replace(/ /, " selected ")}? This can't be undone.` : "Discard this hunk? This can't be undone.",
        "Discard",
      );
      if (!ok) return;
    }
    setActing(true);
    try {
      await run({ kind: "Patch", action, path: file.path, hunk, lines, hash });
    } finally {
      // Success or failure, show what the file looks like now.
      setSelection(null);
      setActing(false);
      setReloads((n) => n + 1);
    }
  };

  const hunkBar = (hunk: number, header: string, style: { top: number; height: number }, key: number) => {
    const picked = selection?.hunk === hunk ? selection.lines : null;
    const noun = picked ? plural(picked.length) : "hunk";
    const off = acting || lockedTitle !== undefined;
    const button = (action: PatchAction, label: string) => (
      <button className="diff-act" disabled={off} title={lockedTitle} onClick={() => void act(action, hunk, picked)}>
        {label}
      </button>
    );
    return (
      <div key={key} className={`diff-row diff-hunk${mode === "split" ? " fit" : ""}`} style={style}>
        <span className="diff-header">{header}</span>
        {actions && (
          <span className="diff-actions">
            {staged ? (
              button("Unstage", `Unstage ${noun}`)
            ) : (
              <>
                {button("Stage", `Stage ${noun}`)}
                {button("Discard", `Discard ${noun}…`)}
              </>
            )}
          </span>
        )}
      </div>
    );
  };

  const rows = [];
  for (let i = first; i <= last; i++) {
    const style = offsets ? { top: offsets[i], height: offsets[i + 1] - offsets[i] } : { top: i * ROW_HEIGHT, height: ROW_HEIGHT };
    if (mode === "split") {
      const r = splitRows[i];
      rows.push(
        "kind" in r ? (
          hunkBar(r.hunk, r.header, style, i)
        ) : (
          <div key={i} className="diff-row split" style={style}>
            <Cell line={r.left} side="left" />
            <Cell line={r.right} side="right" />
          </div>
        ),
      );
    } else {
      const r = unified[i];
      if ("kind" in r) {
        rows.push(hunkBar(r.hunk, r.header, style, i));
        continue;
      }
      const changed = actions && r.line.kind !== "Context";
      // Why this changed line can't be picked on its own (the whole hunk still can be).
      const wholeOnly = changed && diff!.hunks[r.hunk].lines.some((l) => l.no_eol) ? NO_EOL_HUNK : undefined;
      const pickable = changed && !acting && lockedTitle === undefined && wholeOnly === undefined;
      const chosen = selection?.hunk === r.hunk && selection.lines.includes(r.index);
      rows.push(
        <div key={i} className={`diff-row ${KIND_CLASS[r.line.kind]}${chosen ? " selected" : ""}`} style={style}>
          <span
            className={`diff-gutter${pickable ? " pick" : ""}`}
            title={wholeOnly}
            onClick={
              pickable
                ? (e) => setSelection((sel) => toggleLine(sel, r.hunk, r.index, e.shiftKey, diff!.hunks[r.hunk].lines))
                : undefined
            }
          >
            <span className="diff-no">{r.line.old_no ?? ""}</span>
            <span className="diff-no">{r.line.new_no ?? ""}</span>
          </span>
          <Code line={r.line} />
        </div>,
      );
    }
  }

  const pick = (m: Mode) => {
    setMode(m);
    write(MODE_KEY, m);
  };

  let body;
  if (error) {
    body = (
      <div className="diff-notice error" role="alert">
        {error}
      </div>
    );
  } else if (!diff) {
    body = <div className="diff-notice">Loading…</div>;
  } else if (diff.binary) {
    body = <div className="diff-notice">Binary file not shown</div>;
  } else if (diff.too_large) {
    body = (
      <div className="diff-notice">
        <div>{`Large diff (${tooLargeSize(diff.too_large)}) not shown`}</div>
        <button className="link" onClick={() => setForce(true)}>
          Load anyway
        </button>
      </div>
    );
  } else if (count === 0) {
    body = <div className="diff-notice">No changes{ignoreWs ? " (ignoring whitespace)" : ""}</div>;
  }

  return (
    <section className="diff-view" aria-label="Diff">
      <div className="diff-toolbar">
        <span className="diff-path" title={file.path}>
          {file.old_path ? `${file.old_path} → ${file.path}` : file.path}
        </span>
        {wip && <span className="diff-side">{staged ? "Staged" : "Unstaged"}</span>}
        <div className="diff-modes">
          <button aria-pressed={mode === "unified"} onClick={() => pick("unified")}>
            Unified
          </button>
          <button aria-pressed={mode === "split"} onClick={() => pick("split")}>
            Split
          </button>
        </div>
        <label>
          <input
            type="checkbox"
            checked={ignoreWs}
            onChange={(e) => {
              setIgnoreWs(e.target.checked);
              write(WS_KEY, e.target.checked ? "1" : "0");
            }}
          />
          Ignore whitespace
        </label>
        <button className="diff-close" aria-label="Close diff" onClick={onClose}>
          ×
        </button>
      </div>
      {/* Always mounted: the virtualization hook attaches to this element once. */}
      <div className="diff-scroll" ref={scrollRef}>
        <span className="diff-charprobe" ref={probeRef} aria-hidden="true">
          {"0".repeat(PROBE_CHARS)}
        </span>
        {body ?? (
          <div className="diff-spacer" style={{ height: totalHeight }}>
            {rows}
          </div>
        )}
      </div>
    </section>
  );
}

/** Size of a collapsed diff: its bytes when the byte cap is why it collapsed, else its lines. */
function tooLargeSize({ lines, bytes }: { lines: number; bytes: number }): string {
  if (bytes <= 0) return `${lines} lines`;
  return bytes >= 1024 * 1024
    ? `${(bytes / (1024 * 1024)).toFixed(1)} MB`
    : `${Math.max(1, Math.round(bytes / 1024))} KB`;
}

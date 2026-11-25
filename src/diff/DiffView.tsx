import { useEffect, useMemo, useRef, useState } from "react";
import { fileDiff } from "../api";
import { useVirtualRows } from "../lib/useVirtualRows";
import type { DiffLine, FileChange, FileDiff } from "../types";
import { toSplitRows, type SplitRow } from "./split";

const ROW_HEIGHT = 18;
const OVERSCAN = 20;
const MODE_KEY = "gitlane.diff.mode";
const WS_KEY = "gitlane.diff.ignoreWhitespace";

type Mode = "unified" | "split";
type UnifiedRow = { kind: "hunk"; header: string } | { line: DiffLine };

interface Props {
  root: string;
  sha: string;
  /** 1-based parent, or null for the first parent. */
  parent: number | null;
  file: FileChange;
  onClose: () => void;
}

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

function Code({ line }: { line: DiffLine }) {
  return (
    <span className="diff-text">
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
      <Code line={line} />
    </div>
  );
}

export function DiffView({ root, sha, parent, file, onClose }: Props) {
  const [mode, setMode] = useState<Mode>(() => (read(MODE_KEY) === "split" ? "split" : "unified"));
  const [ignoreWs, setIgnoreWs] = useState(() => read(WS_KEY) === "1");
  const [force, setForce] = useState(false);
  const [diff, setDiff] = useState<FileDiff | null>(null);
  const [error, setError] = useState<string | null>(null);
  const scrollRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    let live = true;
    setDiff(null);
    setError(null);
    fileDiff(root, sha, parent, file.path, file.old_path, ignoreWs, force).then(
      (d) => live && setDiff(d),
      (e) => live && setError(message(e)),
    );
    return () => {
      live = false;
    };
  }, [root, sha, parent, file.path, file.old_path, ignoreWs, force]);

  // Esc closes the diff, unless it is meant for a text field.
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      const t = e.target as HTMLElement | null;
      const textField =
        t && ((t.tagName === "INPUT" && (t as HTMLInputElement).type !== "checkbox") || t.tagName === "TEXTAREA" || t.isContentEditable);
      if (textField) return;
      onCloseRef.current();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const unified = useMemo<UnifiedRow[]>(
    () =>
      diff
        ? diff.hunks.flatMap((h) => [{ kind: "hunk" as const, header: h.header }, ...h.lines.map((line) => ({ line }))])
        : [],
    [diff],
  );
  const splitRows = useMemo<SplitRow[]>(() => (diff && mode === "split" ? toSplitRows(diff.hunks) : []), [diff, mode]);
  const count = mode === "split" ? splitRows.length : unified.length;
  const { first, last, totalHeight } = useVirtualRows({ count, rowHeight: ROW_HEIGHT, overscan: OVERSCAN, scrollRef });

  const rows = [];
  for (let i = first; i <= last; i++) {
    const style = { top: i * ROW_HEIGHT, height: ROW_HEIGHT };
    if (mode === "split") {
      const r = splitRows[i];
      rows.push(
        "kind" in r ? (
          <div key={i} className="diff-row diff-hunk" style={style}>
            {r.header}
          </div>
        ) : (
          <div key={i} className="diff-row split" style={style}>
            <Cell line={r.left} side="left" />
            <Cell line={r.right} side="right" />
          </div>
        ),
      );
    } else {
      const r = unified[i];
      rows.push(
        "kind" in r ? (
          <div key={i} className="diff-row diff-hunk" style={style}>
            {r.header}
          </div>
        ) : (
          <div key={i} className={`diff-row ${KIND_CLASS[r.line.kind]}`} style={style}>
            <span className="diff-no">{r.line.old_no ?? ""}</span>
            <span className="diff-no">{r.line.new_no ?? ""}</span>
            <Code line={r.line} />
          </div>
        ),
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

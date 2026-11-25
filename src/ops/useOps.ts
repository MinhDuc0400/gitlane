import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useRef, useState } from "react";
import { opCancel, runOp } from "../api";
import type { Op, OpOutputEvent, OpResult } from "../types";

/**
 * How an op ended. `cancelled` is true exactly when the error is `"Cancelled"`, the Display of
 * the backend's `GitError::Cancelled` (an op stopped through `cancel()`); callers can rely on
 * it to skip reporting a failure the user asked for (`useOps` itself never passes a cancel
 * to `onError`).
 */
export type OpOutcome = { ok: true; result: OpResult } | { ok: false; error: string; cancelled: boolean };

export interface RunOpts {
  /** Show the output panel (titled `label`) with the op's streamed output. */
  stream?: boolean;
  /** Do not report a failure through `onError` (the caller shows it its own way). A cancelled
   * op is never reported there. */
  quietError?: boolean;
  /** Run now, outside the queue, without the panel (e.g. a background fetch). */
  background?: boolean;
  label?: string;
}

export type RunOp = (op: Op, opts?: RunOpts) => Promise<OpOutcome>;

/**
 * The message a caller should toast for `out`, if any. A result with a restore point gets its
 * toast (message plus the Restore action) from the app's tracked run, so callers leave it alone.
 */
export const noteText = (out: OpOutcome): string | null =>
  out.ok && out.result.message && !out.result.restore ? out.result.message : null;

export interface OpPanelState {
  label: string;
  lines: { text: string; stderr: boolean }[];
  running: boolean;
  error: string | null;
}

/** Lines the panel keeps (the newest). */
export const MAX_PANEL_LINES = 2000;
/** The panel closes itself this long after a successful op. */
export const PANEL_HIDE_MS = 1500;
const CANCELLED = "Cancelled";

// Op ids are unique across hooks (and tabs): the backend keys cancel handles by them.
let nextOpId = 0;

const message = (e: unknown) => (typeof e === "string" ? e : e instanceof Error ? e.message : String(e));

/**
 * Runs ops for `root` strictly one after another (background ops excepted), with an output
 * panel for streamed ones. Failures go to `onError` (git's error, verbatim) unless quiet.
 */
export function useOps(root: string | null, onError: (message: string) => void) {
  const [panel, setPanel] = useState<OpPanelState | null>(null);
  const [pending, setPending] = useState(0);

  const queue = useRef<Promise<unknown>>(Promise.resolve());
  // The queued op now running (what `cancel` stops) and the op the panel shows.
  const running = useRef<number | null>(null);
  const streamed = useRef<number | null>(null);
  const hideTimer = useRef<ReturnType<typeof setTimeout>>();
  const onErrorRef = useRef(onError);
  onErrorRef.current = onError;

  useEffect(() => {
    let off: (() => void) | undefined;
    let disposed = false;
    void listen<OpOutputEvent>("op-output", (e) => {
      const { op_id, line, stderr } = e.payload;
      if (op_id !== streamed.current) return;
      setPanel((p) => {
        if (!p) return p;
        const keep = p.lines.length >= MAX_PANEL_LINES ? p.lines.slice(p.lines.length - MAX_PANEL_LINES + 1) : p.lines;
        return { ...p, lines: [...keep, { text: line, stderr }] };
      });
    }).then((un) => {
      if (disposed) un();
      else off = un;
    });
    return () => {
      disposed = true;
      off?.();
      clearTimeout(hideTimer.current);
    };
  }, []);

  const run = useCallback<RunOp>(
    (op, opts = {}) => {
      const background = opts.background ?? false;
      const stream = (opts.stream ?? false) && !background;
      const exec = async (): Promise<OpOutcome> => {
        if (root === null) {
          const error = "No repository is open.";
          if (!opts.quietError) onErrorRef.current(error);
          return { ok: false, error, cancelled: false };
        }
        const id = ++nextOpId;
        if (!background) running.current = id;
        if (stream) {
          clearTimeout(hideTimer.current);
          streamed.current = id;
          setPanel({ label: opts.label ?? "", lines: [], running: true, error: null });
        }
        const mine = () => stream && streamed.current === id;
        try {
          const result = await runOp(root, id, op);
          if (mine()) {
            setPanel((p) => p && { ...p, running: false });
            hideTimer.current = setTimeout(() => {
              if (streamed.current !== id) return;
              streamed.current = null;
              setPanel(null);
            }, PANEL_HIDE_MS);
          }
          return { ok: true, result };
        } catch (e) {
          const error = message(e);
          const cancelled = error === CANCELLED;
          if (mine()) setPanel((p) => p && { ...p, running: false, error });
          // A cancel is what the user asked for: the panel says "Cancelled", no banner.
          if (!cancelled && !opts.quietError) onErrorRef.current(error);
          return { ok: false, error, cancelled };
        } finally {
          if (running.current === id) running.current = null;
        }
      };
      if (background) return exec();
      setPending((n) => n + 1);
      const next = queue.current.then(exec);
      // `exec` never rejects; the catch only keeps the chain alive if that ever changes.
      queue.current = next.catch(() => undefined);
      void next.finally(() => setPending((n) => n - 1));
      return next;
    },
    [root],
  );

  const cancel = useCallback(() => {
    const id = running.current;
    if (id !== null) void opCancel(id).catch(() => undefined);
  }, []);

  const closePanel = useCallback(() => {
    clearTimeout(hideTimer.current);
    streamed.current = null;
    setPanel(null);
  }, []);

  return { run, busy: pending > 0, panel, cancel, closePanel };
}

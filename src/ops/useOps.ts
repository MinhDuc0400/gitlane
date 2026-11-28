import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useRef, useState } from "react";
import { opCancel, runOp } from "../api";
import type { Op, OpOutputEvent, OpResult, RestorePoint } from "../types";

/**
 * How an op ended. `cancelled` is true exactly when the error is `"Cancelled"`, the Display of
 * the backend's `GitError::Cancelled` (an op stopped through `cancel()`); callers can rely on
 * it to skip reporting a failure the user asked for (`useOps` itself never passes a cancel
 * to `onError`). `restore` is set on a cancel that landed after the op had moved HEAD (the
 * backend's `CancelledAfterMove`): it undoes that move.
 */
export type OpOutcome =
  | { ok: true; result: OpResult }
  | { ok: false; error: string; cancelled: boolean; restore?: RestorePoint };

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
 * `what` (e.g. "merge of side") is for ops that can succeed without changing anything: a success
 * with neither a restore point nor a message then says "Nothing to do: {what}."
 */
export const noteText = (out: OpOutcome, what?: string): string | null => {
  if (!out.ok || out.result.restore) return null;
  if (out.result.message) return out.result.message;
  return what ? `Nothing to do: ${what}.` : null;
};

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

/** The backend's `OpError::CancelledAfterMove`: `{ message: "Cancelled", restore }`. */
const cancelledAfterMove = (e: unknown): RestorePoint | null =>
  typeof e === "object" && e !== null && !(e instanceof Error) && "restore" in e && "message" in e && e.message === CANCELLED
    ? (e.restore as RestorePoint)
    : null;

/** One repo's ops: its queue, the op it is running, and its output panel. */
interface Lane {
  queue: Promise<unknown>;
  pending: number;
  // The queued op now running (what `cancel` stops) and the op the panel shows.
  running: number | null;
  streamed: number | null;
  panel: OpPanelState | null;
  hideTimer?: ReturnType<typeof setTimeout>;
  // What the running op is called (its label, else its kind), for "close this tab?".
  runningLabel: string | null;
  // Set when its tab closed: ops still queued on it are dropped.
  released: boolean;
}

const newLane = (): Lane => ({
  queue: Promise.resolve(),
  pending: 0,
  running: null,
  runningLabel: null,
  streamed: null,
  panel: null,
  released: false,
});

/**
 * Runs ops strictly one after another per repo root (background ops excepted), with an output
 * panel per root for streamed ones. `run`, `busy`, `panel`, `cancel` and `closePanel` are those
 * of `root` (the active tab); a `run` keeps acting on the root it was created for, so an op
 * queued before a tab switch still runs on its own repo. `release(root)` is for a closed tab: it
 * cancels the running op and drops the queued ones. Failures go to `onError` (git's error,
 * verbatim, and the root the op ran on) unless quiet.
 */
export function useOps(root: string | null, onError: (message: string, root: string | null) => void) {
  const lanes = useRef(new Map<string, Lane>());
  // Lanes are mutated in place; this re-renders the hook's user when one changes.
  const [, setVersion] = useState(0);
  const changed = useCallback(() => setVersion((v) => v + 1), []);
  const onErrorRef = useRef(onError);
  onErrorRef.current = onError;

  const laneOf = useCallback((r: string) => {
    let lane = lanes.current.get(r);
    if (!lane) {
      lane = newLane();
      lanes.current.set(r, lane);
    }
    return lane;
  }, []);

  useEffect(() => {
    let off: (() => void) | undefined;
    let disposed = false;
    const all = lanes.current;
    void listen<OpOutputEvent>("op-output", (e) => {
      const { op_id, line, stderr } = e.payload;
      for (const lane of all.values()) {
        const p = lane.panel;
        if (lane.streamed !== op_id || !p) continue;
        const keep = p.lines.length >= MAX_PANEL_LINES ? p.lines.slice(p.lines.length - MAX_PANEL_LINES + 1) : p.lines;
        lane.panel = { ...p, lines: [...keep, { text: line, stderr }] };
        changed();
        return;
      }
    }).then((un) => {
      if (disposed) un();
      else off = un;
    });
    return () => {
      disposed = true;
      off?.();
      for (const lane of all.values()) clearTimeout(lane.hideTimer);
    };
  }, [changed]);

  const run = useCallback<RunOp>(
    (op, opts = {}) => {
      const background = opts.background ?? false;
      const stream = (opts.stream ?? false) && !background;
      if (root === null) {
        const error = "No repository is open.";
        if (!opts.quietError) onErrorRef.current(error, null);
        return Promise.resolve({ ok: false, error, cancelled: false });
      }
      const lane = laneOf(root);
      const exec = async (): Promise<OpOutcome> => {
        // Its tab closed while this op waited: drop it, as if cancelled.
        if (lane.released) return { ok: false, error: CANCELLED, cancelled: true };
        const id = ++nextOpId;
        if (!background) {
          lane.running = id;
          lane.runningLabel = opts.label ?? op.kind;
        }
        if (stream) {
          clearTimeout(lane.hideTimer);
          lane.streamed = id;
          lane.panel = { label: opts.label ?? "", lines: [], running: true, error: null };
          changed();
        }
        const mine = () => stream && lane.streamed === id;
        try {
          const result = await runOp(root, id, op);
          if (mine()) {
            lane.panel = lane.panel && { ...lane.panel, running: false };
            changed();
            lane.hideTimer = setTimeout(() => {
              if (lane.streamed !== id) return;
              lane.streamed = null;
              lane.panel = null;
              changed();
            }, PANEL_HIDE_MS);
          }
          return { ok: true, result };
        } catch (e) {
          const restore = cancelledAfterMove(e);
          const error = restore ? CANCELLED : message(e);
          const cancelled = error === CANCELLED;
          if (mine()) {
            lane.panel = lane.panel && { ...lane.panel, running: false, error };
            changed();
          }
          // A cancel is what the user asked for: the panel says "Cancelled", no banner.
          if (!cancelled && !opts.quietError) onErrorRef.current(error, root);
          return restore ? { ok: false, error, cancelled, restore } : { ok: false, error, cancelled };
        } finally {
          if (lane.running === id) {
            lane.running = null;
            lane.runningLabel = null;
          }
        }
      };
      if (background) return exec();
      lane.pending += 1;
      changed();
      const next = lane.queue.then(exec);
      // `exec` never rejects; the catch only keeps the chain alive if that ever changes.
      lane.queue = next.catch(() => undefined);
      void next.finally(() => {
        lane.pending -= 1;
        changed();
      });
      return next;
    },
    [root, laneOf, changed],
  );

  const cancel = useCallback(() => {
    const id = root !== null ? (lanes.current.get(root)?.running ?? null) : null;
    if (id !== null) void opCancel(id).catch(() => undefined);
  }, [root]);

  const closePanel = useCallback(() => {
    const lane = root !== null ? lanes.current.get(root) : undefined;
    if (!lane) return;
    clearTimeout(lane.hideTimer);
    lane.streamed = null;
    lane.panel = null;
    changed();
  }, [root, changed]);

  /** A tab of `r` closed: stop its running op, drop its queue and panel. */
  const release = useCallback(
    (r: string) => {
      const lane = lanes.current.get(r);
      if (!lane) return;
      lanes.current.delete(r);
      lane.released = true;
      clearTimeout(lane.hideTimer);
      lane.streamed = null;
      lane.panel = null;
      if (lane.running !== null) void opCancel(lane.running).catch(() => undefined);
      changed();
    },
    [changed],
  );

  /** The label of the op running on `r`'s queue (closing its last tab would cancel it), or null. */
  const runningLabel = useCallback((r: string) => {
    const l = lanes.current.get(r);
    return l && l.running !== null ? l.runningLabel : null;
  }, []);

  const lane = root !== null ? lanes.current.get(root) : undefined;
  return { run, busy: (lane?.pending ?? 0) > 0, panel: lane?.panel ?? null, cancel, closePanel, release, runningLabel };
}

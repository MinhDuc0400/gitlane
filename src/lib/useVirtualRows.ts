import { type RefObject, useLayoutEffect, useRef, useState } from "react";

export interface VirtualRowsOpts {
  count: number;
  rowHeight: number;
  /** Extra rows rendered above and below the viewport. */
  overscan: number;
  /** The scrolling element; it must be mounted with the component that calls the hook. */
  scrollRef: RefObject<HTMLElement | null>;
  /**
   * Rows of varying height: `offsets[i]` is the top of row `i` and `offsets[count]` the total
   * height (`count + 1` entries). Without it every row is `rowHeight` tall.
   */
  offsets?: number[];
}

export interface VirtualRows {
  first: number;
  last: number;
  totalHeight: number;
}

/** The row that contains pixel `y`: the last `i` with `offsets[i] <= y`. */
export function rowAt(offsets: number[], y: number): number {
  let lo = 0;
  let hi = offsets.length - 1;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (offsets[mid] <= y) lo = mid;
    else hi = mid - 1;
  }
  return lo;
}

/**
 * The window of rows `[first, last]` to render (empty when `last < first`). Re-renders only
 * when the window changes, not on every scroll event.
 */
export function useVirtualRows({ count, rowHeight, overscan, scrollRef, offsets }: VirtualRowsOpts): VirtualRows {
  // First row touching the viewport and one past the last row touching it.
  const [view, setView] = useState({ top: 0, bottom: 0 });
  const offsetsRef = useRef(offsets);
  offsetsRef.current = offsets;

  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const update = () => {
      // Quantise to rows so scrolling within a row does not re-render.
      const o = offsetsRef.current;
      const end = el.scrollTop + el.clientHeight;
      const top = o ? rowAt(o, el.scrollTop) : Math.floor(el.scrollTop / rowHeight);
      const bottom = o ? rowAt(o, Math.max(end - 1, 0)) + 1 : Math.ceil(end / rowHeight);
      setView((v) => (v.top === top && v.bottom === bottom ? v : { top, bottom }));
    };
    update();
    el.addEventListener("scroll", update, { passive: true });
    const ro = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(update);
    ro?.observe(el);
    return () => {
      el.removeEventListener("scroll", update);
      ro?.disconnect();
    };
    // New offsets move the rows under the viewport, so the window is recomputed for them.
  }, [scrollRef, rowHeight, offsets]);

  const first = Math.max(0, Math.min(view.top, count) - overscan);
  const last = Math.min(count - 1, view.bottom + overscan - 1);
  return { first: count === 0 ? 0 : first, last, totalHeight: offsets ? offsets[offsets.length - 1] : count * rowHeight };
}

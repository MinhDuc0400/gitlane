import { type RefObject, useLayoutEffect, useState } from "react";

export interface VirtualRowsOpts {
  count: number;
  rowHeight: number;
  /** Extra rows rendered above and below the viewport. */
  overscan: number;
  /** The scrolling element; it must be mounted with the component that calls the hook. */
  scrollRef: RefObject<HTMLElement | null>;
}

export interface VirtualRows {
  first: number;
  last: number;
  totalHeight: number;
}

/**
 * The window of rows `[first, last]` to render (empty when `last < first`). Re-renders only
 * when the window changes, not on every scroll event.
 */
export function useVirtualRows({ count, rowHeight, overscan, scrollRef }: VirtualRowsOpts): VirtualRows {
  // First row touching the viewport and one past the last row touching it.
  const [view, setView] = useState({ top: 0, bottom: 0 });

  useLayoutEffect(() => {
    const el = scrollRef.current;
    if (!el) return;
    const update = () => {
      // Quantise to rows so scrolling within a row does not re-render.
      const top = Math.floor(el.scrollTop / rowHeight);
      const bottom = Math.ceil((el.scrollTop + el.clientHeight) / rowHeight);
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
  }, [scrollRef, rowHeight]);

  const first = Math.max(0, Math.min(view.top, count) - overscan);
  const last = Math.min(count - 1, view.bottom + overscan - 1);
  return { first: count === 0 ? 0 : first, last, totalHeight: count * rowHeight };
}

// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useRef } from "react";
import { afterEach, beforeEach, expect, test } from "vitest";
import { useVirtualRows } from "./useVirtualRows";

const original = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientHeight");
beforeEach(() => {
  Object.defineProperty(HTMLElement.prototype, "clientHeight", {
    configurable: true,
    get() {
      return (this as HTMLElement).dataset.testid === "scroller" ? 240 : 0;
    },
  });
});
afterEach(() => {
  cleanup();
  if (original) Object.defineProperty(HTMLElement.prototype, "clientHeight", original);
});

function Probe({ count }: { count: number }) {
  const ref = useRef<HTMLDivElement>(null);
  const { first, last, totalHeight } = useVirtualRows({ count, rowHeight: 24, overscan: 5, scrollRef: ref });
  return (
    <div ref={ref} data-testid="scroller">
      <span data-testid="out">{`${first},${last},${totalHeight}`}</span>
    </div>
  );
}

test("window_covers_viewport_plus_overscan", () => {
  render(<Probe count={100_000} />);
  // 240 px / 24 px = 10 visible rows, plus 5 overscan below.
  expect(screen.getByTestId("out")).toHaveTextContent("0,14,2400000");
});

test("window_follows_scroll", () => {
  render(<Probe count={100_000} />);
  const el = screen.getByTestId("scroller");
  el.scrollTop = 2400; // row 100 at the top
  act(() => {
    fireEvent.scroll(el);
  });
  expect(screen.getByTestId("out")).toHaveTextContent("95,114,2400000");
});

test("window_is_clamped_to_count", () => {
  render(<Probe count={3} />);
  expect(screen.getByTestId("out")).toHaveTextContent("0,2,72");
});

test("empty_list_has_empty_window", () => {
  render(<Probe count={0} />);
  expect(screen.getByTestId("out")).toHaveTextContent("0,-1,0");
});

function Varied({ offsets }: { offsets: number[] }) {
  const ref = useRef<HTMLDivElement>(null);
  const { first, last, totalHeight } = useVirtualRows({ count: offsets.length - 1, rowHeight: 24, overscan: 1, scrollRef: ref, offsets });
  return (
    <div ref={ref} data-testid="scroller">
      <span data-testid="out">{`${first},${last},${totalHeight}`}</span>
    </div>
  );
}

test("variable_heights_follow_offsets", () => {
  // Ten rows of 100 px: a 240 px viewport touches rows 0..2, plus 1 overscan.
  const offsets = Array.from({ length: 11 }, (_, i) => i * 100);
  render(<Varied offsets={offsets} />);
  expect(screen.getByTestId("out")).toHaveTextContent("0,3,1000");
  const el = screen.getByTestId("scroller");
  el.scrollTop = 450; // row 4 at the top, the viewport ends in row 6
  act(() => {
    fireEvent.scroll(el);
  });
  expect(screen.getByTestId("out")).toHaveTextContent("3,7,1000");
});

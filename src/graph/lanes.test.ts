import { expect, test, vi } from "vitest";
import { HEAD_FILL, drawLanes, graphColumnWidth, segmentLine } from "./lanes";
import { fakeRow } from "./testRows";

test("segment_lines_follow_lane_geometry", () => {
  expect(segmentLine({ kind: "Pass", lane: 2 }, 0, 48, 24, 12)).toEqual({ x1: 30, y1: 48, x2: 30, y2: 72 });
  expect(segmentLine({ kind: "ToNode", lane: 1 }, 0, 48, 24, 12)).toEqual({ x1: 18, y1: 48, x2: 6, y2: 60 });
  expect(segmentLine({ kind: "FromNode", lane: 3 }, 0, 48, 24, 12)).toEqual({
    x1: 6,
    y1: 60,
    x2: 42,
    y2: 72,
  });
});

test("graph_column_width_is_clamped", () => {
  expect(graphColumnWidth(0)).toBe(48);
  expect(graphColumnWidth(5)).toBe(72);
  expect(graphColumnWidth(1000)).toBe(480);
});

function fakeCtx() {
  return {
    beginPath: vi.fn(),
    moveTo: vi.fn(),
    lineTo: vi.fn(),
    bezierCurveTo: vi.fn(),
    stroke: vi.fn(),
    fill: vi.fn(),
    arc: vi.fn(),
    strokeStyle: "",
    fillStyle: "",
    lineWidth: 0,
  };
}

test("draw_lanes_places_nodes_and_wraps_colours", () => {
  const ctx = fakeCtx();
  const palette = ["c0", "c1", "c2", "c3", "c4", "c5", "c6", "c7"];
  const strokes: string[] = [];
  const fills: string[] = [];
  ctx.stroke.mockImplementation(() => strokes.push(ctx.strokeStyle));
  ctx.fill.mockImplementation(() => fills.push(ctx.fillStyle));
  const rows = [fakeRow(10, { lane: 1, color: 9 }), fakeRow(12, { lane: 0, is_head: true })];
  drawLanes(ctx as unknown as CanvasRenderingContext2D, rows, {
    firstRowTop: -6,
    rowHeight: 24,
    laneWidth: 12,
    palette,
  });
  // Row 10's node is lane 1 at its centre; row 12 sits two rows lower (gap for row 11).
  expect(ctx.arc).toHaveBeenNthCalledWith(1, 18, 6, 4, 0, Math.PI * 2);
  expect(ctx.arc).toHaveBeenNthCalledWith(2, 6, 54, 4, 0, Math.PI * 2);
  // Colour 9 wraps to palette[1]: a filled dot. The HEAD commit is a ring: a stroked
  // circle in its lane colour over a background-filled centre.
  expect(fills[0]).toBe("c1");
  expect(fills[1]).toBe(HEAD_FILL);
  expect(strokes[strokes.length - 1]).toBe("c0");
});

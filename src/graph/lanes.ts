import type { GraphRow, Segment } from "../types";

export const ROW_HEIGHT = 24;
export const LANE_WIDTH = 12;
export const NODE_RADIUS = 4;
/** Centre of the HEAD ring: the graph background. */
export const HEAD_FILL = "#1b1d23";
export const PALETTE = ["#4c8dff", "#7fd4a0", "#f2a65a", "#e06c75", "#c678dd", "#56b6c2", "#e5c07b", "#98c379"];

export interface Line {
  x1: number;
  y1: number;
  x2: number;
  y2: number;
}

export interface LaneOpts {
  /** Top of `rows[0]`; later rows sit at `(row.row - rows[0].row) * rowHeight` below it. */
  firstRowTop: number;
  rowHeight: number;
  laneWidth: number;
  palette: string[];
}

/** Width of the graph column for a view `width` lanes wide. */
export const graphColumnWidth = (width: number) => Math.min(480, Math.max(48, width * LANE_WIDTH + LANE_WIDTH));

const laneX = (lane: number, laneWidth: number) => lane * laneWidth + laneWidth / 2;

/**
 * Pass runs top to bottom in its lane; ToNode joins the top of its lane to the node at the
 * row's centre; FromNode leaves the node for the bottom of its lane.
 */
export function segmentLine(
  seg: Pick<Segment, "kind" | "lane">,
  nodeLane: number,
  rowTop: number,
  rowHeight: number,
  laneWidth: number,
): Line {
  const x = laneX(seg.lane, laneWidth);
  const node = laneX(nodeLane, laneWidth);
  const mid = rowTop + rowHeight / 2;
  const bottom = rowTop + rowHeight;
  switch (seg.kind) {
    case "Pass":
      return { x1: x, y1: rowTop, x2: x, y2: bottom };
    case "ToNode":
      return { x1: x, y1: rowTop, x2: node, y2: mid };
    case "FromNode":
      return { x1: node, y1: mid, x2: x, y2: bottom };
  }
}

const colour = (palette: string[], c: number) => palette[c % palette.length];

/** Segments first, then nodes on top. Lines between lanes are drawn as smooth S-curves. */
export function drawLanes(ctx: CanvasRenderingContext2D, rows: GraphRow[], opts: LaneOpts): void {
  if (rows.length === 0) return;
  const { firstRowTop, rowHeight, laneWidth, palette } = opts;
  const top = (r: GraphRow) => firstRowTop + (r.row - rows[0].row) * rowHeight;
  ctx.lineWidth = 2;
  for (const r of rows) {
    const rowTop = top(r);
    for (const seg of r.segments) {
      const { x1, y1, x2, y2 } = segmentLine(seg, r.lane, rowTop, rowHeight, laneWidth);
      ctx.strokeStyle = colour(palette, seg.color);
      ctx.beginPath();
      ctx.moveTo(x1, y1);
      if (x1 === x2) {
        ctx.lineTo(x2, y2);
      } else {
        const my = (y1 + y2) / 2;
        ctx.bezierCurveTo(x1, my, x2, my, x2, y2);
      }
      ctx.stroke();
    }
  }
  for (const r of rows) {
    const x = laneX(r.lane, laneWidth);
    const y = top(r) + rowHeight / 2;
    ctx.beginPath();
    ctx.arc(x, y, NODE_RADIUS, 0, Math.PI * 2);
    if (r.is_head) {
      ctx.fillStyle = HEAD_FILL;
      ctx.fill();
      ctx.strokeStyle = colour(palette, r.color);
      ctx.stroke();
    } else {
      ctx.fillStyle = colour(palette, r.color);
      ctx.fill();
    }
  }
}

export interface ViewportOpts {
  /** CSS pixels. */
  width: number;
  height: number;
  scrollTop: number;
  len: number;
  rowAt: (row: number) => GraphRow | undefined;
}

/**
 * Sizes `canvas` to the viewport at the device pixel ratio (crisp lines) and draws the cached
 * rows that touch it. Returns how many rows were drawn.
 */
export function paintViewport(canvas: HTMLCanvasElement, opts: ViewportOpts): number {
  const { width, height, scrollTop, len, rowAt } = opts;
  const dpr = window.devicePixelRatio || 1;
  const pw = Math.round(width * dpr);
  const ph = Math.round(height * dpr);
  if (canvas.width !== pw || canvas.height !== ph) {
    canvas.width = pw;
    canvas.height = ph;
    canvas.style.width = `${width}px`;
    canvas.style.height = `${height}px`;
  }
  const ctx = canvas.getContext("2d");
  if (!ctx) return 0;
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, width, height);
  const rows: GraphRow[] = [];
  const end = Math.min(len - 1, Math.floor((scrollTop + height) / ROW_HEIGHT));
  for (let r = Math.floor(scrollTop / ROW_HEIGHT); r <= end; r++) {
    const row = rowAt(r);
    if (row) rows.push(row);
  }
  if (rows.length === 0) return 0;
  drawLanes(ctx, rows, {
    firstRowTop: rows[0].row * ROW_HEIGHT - scrollTop,
    rowHeight: ROW_HEIGHT,
    laneWidth: LANE_WIDTH,
    palette: PALETTE,
  });
  return rows.length;
}

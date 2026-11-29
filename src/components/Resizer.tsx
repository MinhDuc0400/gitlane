import { useRef, type RefObject } from "react";
import { clampWidth } from "./panelWidth";

interface Props {
  /** Which panel it resizes. The left panel grows when the line moves right, the right panel when it moves left. */
  panel: "left" | "right";
  label: string;
  value: number;
  min: number;
  max: number;
  /** Restored by a double click. */
  def: number;
  /** The element whose CSS variable follows the mouse during a drag (no re-render per move). */
  target: RefObject<HTMLElement | null>;
  cssVar: string;
  /** The new width: once when a drag ends, and on every key press. */
  onChange: (width: number) => void;
}

const STEP = 16;
const BIG_STEP = 64;

/** The line between a side panel and the centre: drag it with the mouse, or focus it and use the arrow keys. */
export function Resizer({ panel, label, value, min, max, def, target, cssVar, onChange }: Props) {
  const drag = useRef<{ x: number; width: number } | null>(null);

  const widthAt = (start: { x: number; width: number }, x: number) =>
    clampWidth(panel === "left" ? start.width + (x - start.x) : start.width - (x - start.x), min, max);

  const onMouseDown = (e: React.MouseEvent) => {
    if (e.button !== 0) return;
    e.preventDefault();
    const start = { x: e.clientX, width: value };
    drag.current = start;
    const body = document.body;
    const before = { cursor: body.style.cursor, select: body.style.userSelect };
    body.style.cursor = "col-resize";
    body.style.userSelect = "none";
    let last = value;
    const move = (ev: MouseEvent) => {
      last = widthAt(start, ev.clientX);
      target.current?.style.setProperty(cssVar, `${last}px`);
    };
    const up = () => {
      window.removeEventListener("mousemove", move);
      window.removeEventListener("mouseup", up);
      body.style.cursor = before.cursor;
      body.style.userSelect = before.select;
      drag.current = null;
      onChange(last);
    };
    window.addEventListener("mousemove", move);
    window.addEventListener("mouseup", up);
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
    e.preventDefault();
    const step = e.shiftKey ? BIG_STEP : STEP;
    const towardsRight = e.key === "ArrowRight";
    const delta = (panel === "left") === towardsRight ? step : -step;
    onChange(clampWidth(value + delta, min, max));
  };

  return (
    <div
      className={`resizer resizer-${panel}`}
      role="separator"
      aria-orientation="vertical"
      aria-label={label}
      aria-valuenow={value}
      aria-valuemin={min}
      aria-valuemax={Math.max(min, max)}
      tabIndex={0}
      title="Drag to resize, double-click to reset"
      onMouseDown={onMouseDown}
      onKeyDown={onKeyDown}
      onDoubleClick={() => onChange(def)}
    />
  );
}

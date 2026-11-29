// @vitest-environment jsdom
import { afterEach, expect, test, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { createRef } from "react";
import { Resizer } from "./Resizer";
import { clampWidth, loadWidth, saveWidth } from "./panelWidth";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  document.body.style.cursor = "";
  document.body.style.userSelect = "";
});

function setup(panel: "left" | "right", value = 240) {
  const onChange = vi.fn();
  const target = createRef<HTMLDivElement>();
  render(
    <div ref={target}>
      <Resizer panel={panel} label="Resize panel" value={value} min={160} max={480} def={240} target={target} cssVar="--w" onChange={onChange} />
    </div>,
  );
  return { onChange, target, sep: screen.getByRole("separator", { name: "Resize panel" }) };
}

test("dragging_the_left_line_right_grows_the_left_panel_and_commits_on_release", () => {
  const { onChange, target, sep } = setup("left");
  fireEvent.mouseDown(sep, { button: 0, clientX: 100 });
  expect(document.body.style.cursor).toBe("col-resize");
  fireEvent.mouseMove(window, { clientX: 150 });
  expect(target.current!.style.getPropertyValue("--w")).toBe("290px");
  expect(onChange).not.toHaveBeenCalled();
  fireEvent.mouseUp(window);
  expect(onChange).toHaveBeenCalledExactlyOnceWith(290);
  expect(document.body.style.cursor).toBe("");
  expect(document.body.style.userSelect).toBe("");
});

test("dragging_the_right_line_left_grows_the_right_panel", () => {
  const { onChange, sep } = setup("right", 320);
  fireEvent.mouseDown(sep, { button: 0, clientX: 500 });
  fireEvent.mouseMove(window, { clientX: 460 });
  fireEvent.mouseUp(window);
  expect(onChange).toHaveBeenCalledExactlyOnceWith(360);
});

test("a_drag_stops_at_the_limits", () => {
  const { onChange, sep } = setup("left");
  fireEvent.mouseDown(sep, { button: 0, clientX: 100 });
  fireEvent.mouseMove(window, { clientX: 5000 });
  fireEvent.mouseUp(window);
  expect(onChange).toHaveBeenLastCalledWith(480);
  fireEvent.mouseDown(sep, { button: 0, clientX: 100 });
  fireEvent.mouseMove(window, { clientX: -5000 });
  fireEvent.mouseUp(window);
  expect(onChange).toHaveBeenLastCalledWith(160);
});

test("moves_after_the_release_do_nothing", () => {
  const { onChange, target, sep } = setup("left");
  fireEvent.mouseDown(sep, { button: 0, clientX: 100 });
  fireEvent.mouseUp(window);
  onChange.mockClear();
  fireEvent.mouseMove(window, { clientX: 300 });
  expect(target.current!.style.getPropertyValue("--w")).toBe("");
  expect(onChange).not.toHaveBeenCalled();
});

test("only_the_primary_button_starts_a_drag", () => {
  const { onChange, sep } = setup("left");
  fireEvent.mouseDown(sep, { button: 2, clientX: 100 });
  fireEvent.mouseMove(window, { clientX: 200 });
  fireEvent.mouseUp(window);
  expect(onChange).not.toHaveBeenCalled();
});

test("arrow_keys_move_the_line_and_shift_moves_it_further", () => {
  const left = setup("left");
  fireEvent.keyDown(left.sep, { key: "ArrowRight" });
  expect(left.onChange).toHaveBeenLastCalledWith(256);
  fireEvent.keyDown(left.sep, { key: "ArrowLeft", shiftKey: true });
  expect(left.onChange).toHaveBeenLastCalledWith(176);
  cleanup();
  const right = setup("right", 320);
  fireEvent.keyDown(right.sep, { key: "ArrowLeft" });
  expect(right.onChange).toHaveBeenLastCalledWith(336);
  fireEvent.keyDown(right.sep, { key: "ArrowRight" });
  expect(right.onChange).toHaveBeenLastCalledWith(304);
});

test("other_keys_are_ignored_and_double_click_resets", () => {
  const { onChange, sep } = setup("left", 300);
  fireEvent.keyDown(sep, { key: "Enter" });
  expect(onChange).not.toHaveBeenCalled();
  fireEvent.doubleClick(sep);
  expect(onChange).toHaveBeenCalledExactlyOnceWith(240);
});

test("the_line_is_a_labelled_focusable_separator_with_its_value", () => {
  const { sep } = setup("left", 300);
  expect(sep).toHaveAttribute("aria-orientation", "vertical");
  expect(sep).toHaveAttribute("aria-valuenow", "300");
  expect(sep).toHaveAttribute("aria-valuemin", "160");
  expect(sep).toHaveAttribute("aria-valuemax", "480");
  expect(sep).toHaveAttribute("tabindex", "0");
});

test("clamp_rounds_and_a_max_below_min_gives_min", () => {
  expect(clampWidth(200.4, 160, 480)).toBe(200);
  expect(clampWidth(100, 160, 480)).toBe(160);
  expect(clampWidth(900, 160, 480)).toBe(480);
  expect(clampWidth(300, 160, 100)).toBe(160);
  expect(clampWidth(Number.NaN, 160, 480)).toBe(160);
});

test("saved_width_round_trips_is_clamped_and_survives_broken_storage", () => {
  const store = new Map<string, string>();
  vi.stubGlobal("localStorage", {
    getItem: (k: string) => store.get(k) ?? null,
    setItem: (k: string, v: string) => void store.set(k, v),
  });
  expect(loadWidth("w", 240, 160, 480)).toBe(240);
  saveWidth("w", 301.6);
  expect(loadWidth("w", 240, 160, 480)).toBe(302);
  saveWidth("w", 9999);
  expect(loadWidth("w", 240, 160, 480)).toBe(480);
  store.set("w", "junk");
  expect(loadWidth("w", 240, 160, 480)).toBe(240);
  vi.stubGlobal("localStorage", {
    getItem: () => {
      throw new Error("blocked");
    },
    setItem: () => {
      throw new Error("blocked");
    },
  });
  expect(loadWidth("w", 240, 160, 480)).toBe(240);
  expect(() => saveWidth("w", 300)).not.toThrow();
});

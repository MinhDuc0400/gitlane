// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { ACTIONS, formatKey } from "./actions";
import { HelpOverlay } from "./HelpOverlay";

afterEach(cleanup);

test("help_overlay_lists_registry", () => {
  render(<HelpOverlay open onClose={() => {}} />);
  const dialog = screen.getByRole("dialog", { name: "Keyboard shortcuts" });
  for (const a of ACTIONS) {
    expect(within(dialog).getAllByText(a.label)).toHaveLength(1);
    expect(within(dialog).getAllByText(formatKey(a.key))).toHaveLength(1);
  }
});

test("closed overlay renders nothing; the close button closes it", () => {
  const onClose = vi.fn();
  const view = render(<HelpOverlay open={false} onClose={onClose} />);
  expect(screen.queryByRole("dialog")).toBeNull();
  view.rerender(<HelpOverlay open onClose={onClose} />);
  fireEvent.click(screen.getByRole("button", { name: "Close shortcuts" }));
  expect(onClose).toHaveBeenCalledTimes(1);
});

test("opening moves focus into the overlay; Escape there closes it", () => {
  const onClose = vi.fn();
  const view = render(<HelpOverlay open={false} onClose={onClose} />);
  view.rerender(<HelpOverlay open onClose={onClose} />);
  const dialog = screen.getByRole("dialog", { name: "Keyboard shortcuts" });
  expect(dialog.contains(document.activeElement)).toBe(true);
  const ev = new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true });
  document.activeElement!.dispatchEvent(ev);
  expect(onClose).toHaveBeenCalledTimes(1);
  // Handled here, so the app-wide Esc does not close a view behind it as well.
  expect(ev.defaultPrevented).toBe(true);
});

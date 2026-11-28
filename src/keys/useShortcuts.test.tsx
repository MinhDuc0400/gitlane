// @vitest-environment jsdom
import { cleanup, fireEvent, render } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { useShortcuts } from "./useShortcuts";

function Host({ handlers, enabled = true }: { handlers: Partial<Record<string, () => void>>; enabled?: boolean }) {
  useShortcuts(handlers, enabled);
  return null;
}

afterEach(() => {
  cleanup();
  document.body.innerHTML = "";
});

const field = (tag: "input" | "textarea") => {
  const el = document.createElement(tag);
  document.body.appendChild(el);
  el.focus();
  return el;
};

test("keys_ignored_in_inputs", () => {
  const stash = vi.fn();
  render(<Host handlers={{ stash }} />);
  const input = field("input");
  expect(document.activeElement).toBe(input);
  fireEvent.keyDown(input, { key: "S", metaKey: true, shiftKey: true });
  expect(stash).not.toHaveBeenCalled();
  fireEvent.keyDown(document.body, { key: "S", metaKey: true, shiftKey: true });
  expect(stash).toHaveBeenCalledTimes(1);
});

test("escape_in_input_is_not_global", () => {
  const closeView = vi.fn();
  render(<Host handlers={{ closeView }} />);
  const area = field("textarea");
  fireEvent.keyDown(area, { key: "Escape" });
  expect(closeView).not.toHaveBeenCalled();
  fireEvent.keyDown(document.body, { key: "Escape" });
  expect(closeView).toHaveBeenCalledTimes(1);
});

test("mod_combinations_fire_in_inputs", () => {
  const find = vi.fn();
  render(<Host handlers={{ find }} />);
  const input = field("input");
  const ev = new KeyboardEvent("keydown", { key: "f", metaKey: true, bubbles: true, cancelable: true });
  input.dispatchEvent(ev);
  expect(find).toHaveBeenCalledTimes(1);
  expect(ev.defaultPrevented).toBe(true);
});

test("disabled_handler_does_not_fire", () => {
  const find = vi.fn();
  render(<Host handlers={{ find }} />);
  // No handler for push: nothing happens, nothing throws, the key is left alone.
  const ev = new KeyboardEvent("keydown", { key: "P", metaKey: true, shiftKey: true, bubbles: true, cancelable: true });
  expect(() => document.body.dispatchEvent(ev)).not.toThrow();
  expect(ev.defaultPrevented).toBe(false);
  expect(find).not.toHaveBeenCalled();
});

test("disabled_hook_fires_nothing", () => {
  const find = vi.fn();
  const view = render(<Host handlers={{ find }} enabled={false} />);
  fireEvent.keyDown(document.body, { key: "f", metaKey: true });
  expect(find).not.toHaveBeenCalled();
  view.rerender(<Host handlers={{ find }} enabled />);
  fireEvent.keyDown(document.body, { key: "f", metaKey: true });
  expect(find).toHaveBeenCalledTimes(1);
});

test("a key a component already handled is not handled again", () => {
  const closeView = vi.fn();
  render(<Host handlers={{ closeView }} />);
  const ev = new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true });
  ev.preventDefault();
  document.body.dispatchEvent(ev);
  expect(closeView).not.toHaveBeenCalled();
});

test("the newest handlers are used without re-subscribing", () => {
  const first = vi.fn();
  const second = vi.fn();
  const view = render(<Host handlers={{ help: first }} />);
  view.rerender(<Host handlers={{ help: second }} />);
  fireEvent.keyDown(document.body, { key: "/", metaKey: true });
  expect(first).not.toHaveBeenCalled();
  expect(second).toHaveBeenCalledTimes(1);
});

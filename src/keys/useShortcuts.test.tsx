// @vitest-environment jsdom
import { cleanup, fireEvent, render } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { setPlatformForTest } from "./platform";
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

const modal = () => {
  const el = document.createElement("div");
  el.setAttribute("role", "dialog");
  el.setAttribute("aria-modal", "true");
  document.body.appendChild(el);
  return el;
};

test("only closeView and help fire while a modal is open", () => {
  const closeTab = vi.fn();
  const newBranch = vi.fn();
  const help = vi.fn();
  const closeView = vi.fn();
  render(<Host handlers={{ closeTab, newBranch, help, closeView }} />);
  const dialog = modal();
  const w = new KeyboardEvent("keydown", { key: "w", metaKey: true, bubbles: true, cancelable: true });
  document.body.dispatchEvent(w);
  fireEvent.keyDown(document.body, { key: "b", metaKey: true });
  expect(closeTab).not.toHaveBeenCalled();
  expect(newBranch).not.toHaveBeenCalled();
  // The skipped key is still prevented, so ⌘W does not fall through to the window menu.
  expect(w.defaultPrevented).toBe(true);
  fireEvent.keyDown(document.body, { key: "/", metaKey: true });
  expect(help).toHaveBeenCalledTimes(1);
  fireEvent.keyDown(document.body, { key: "Escape" });
  expect(closeView).toHaveBeenCalledTimes(1);
  dialog.remove();
  fireEvent.keyDown(document.body, { key: "w", metaKey: true });
  expect(closeTab).toHaveBeenCalledTimes(1);
});

test("on other platforms Ctrl is the mod key and Meta does nothing", () => {
  setPlatformForTest("other");
  const closeTab = vi.fn();
  render(<Host handlers={{ closeTab }} />);
  const meta = new KeyboardEvent("keydown", { key: "w", metaKey: true, bubbles: true, cancelable: true });
  document.body.dispatchEvent(meta);
  expect(closeTab).not.toHaveBeenCalled();
  expect(meta.defaultPrevented).toBe(false);
  const ctrl = new KeyboardEvent("keydown", { key: "w", ctrlKey: true, bubbles: true, cancelable: true });
  document.body.dispatchEvent(ctrl);
  expect(closeTab).toHaveBeenCalledTimes(1);
  expect(ctrl.defaultPrevented).toBe(true);
});

test("on other platforms git-op keys stay quiet while typing and whileTyping keys still fire", () => {
  setPlatformForTest("other");
  const newBranch = vi.fn();
  const find = vi.fn();
  render(<Host handlers={{ newBranch, find }} />);
  const input = field("input");
  fireEvent.keyDown(input, { key: "b", ctrlKey: true });
  expect(newBranch).not.toHaveBeenCalled();
  fireEvent.keyDown(input, { key: "f", ctrlKey: true });
  expect(find).toHaveBeenCalledTimes(1);
});

test("on other platforms a bound Ctrl key is still prevented while a modal is open", () => {
  setPlatformForTest("other");
  const closeTab = vi.fn();
  render(<Host handlers={{ closeTab }} />);
  const dialog = modal();
  const w = new KeyboardEvent("keydown", { key: "w", ctrlKey: true, bubbles: true, cancelable: true });
  document.body.dispatchEvent(w);
  expect(closeTab).not.toHaveBeenCalled();
  expect(w.defaultPrevented).toBe(true);
  dialog.remove();
});

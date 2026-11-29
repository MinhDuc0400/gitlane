// @vitest-environment jsdom
import { cleanup, fireEvent, render } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { setPlatformForTest } from "./platform";
import { useShortcuts } from "./useShortcuts";

function Host({ handlers = {} }: { handlers?: Partial<Record<string, () => void>> }) {
  useShortcuts(handlers, true);
  return null;
}

afterEach(() => {
  cleanup();
  document.body.innerHTML = "";
});

/** `fireEvent` returns false when a listener called `preventDefault`. */
const prevented = (target: Element | Document, init: KeyboardEventInit) => !fireEvent.keyDown(target, init);

const BROWSER_KEYS: [string, KeyboardEventInit][] = [
  ["F5", { key: "F5" }],
  ["Ctrl+R", { key: "r", ctrlKey: true }],
  ["Ctrl+Shift+R", { key: "R", ctrlKey: true, shiftKey: true }],
  ["Ctrl+P", { key: "p", ctrlKey: true }],
  ["F3", { key: "F3" }],
  ["Ctrl+G", { key: "g", ctrlKey: true }],
  ["Ctrl+F", { key: "f", ctrlKey: true }],
];

test.each(BROWSER_KEYS)("on other platforms %s is prevented with no handler registered", (_name, init) => {
  setPlatformForTest("other");
  render(<Host />);
  expect(prevented(document.body, init)).toBe(true);
});

test.each(BROWSER_KEYS)("on other platforms %s is prevented while typing in an input", (_name, init) => {
  setPlatformForTest("other");
  render(<Host />);
  const input = document.createElement("input");
  document.body.appendChild(input);
  input.focus();
  expect(prevented(input, init)).toBe(true);
});

test("a registered action still runs for a guarded key", () => {
  setPlatformForTest("other");
  const find = vi.fn();
  const reload = vi.fn();
  render(<Host handlers={{ find, reload }} />);
  expect(prevented(document.body, { key: "f", ctrlKey: true })).toBe(true);
  expect(find).toHaveBeenCalledTimes(1);
  expect(prevented(document.body, { key: "r", ctrlKey: true })).toBe(true);
  expect(reload).toHaveBeenCalledTimes(1);
});

test("a guarded key does not stop propagation", () => {
  setPlatformForTest("other");
  render(<Host />);
  const seen = vi.fn();
  document.body.addEventListener("keydown", seen);
  fireEvent.keyDown(document.body, { key: "F5" });
  expect(seen).toHaveBeenCalledTimes(1);
});

test.each(BROWSER_KEYS)("on a Mac %s is left alone", (_name, init) => {
  setPlatformForTest("mac");
  render(<Host />);
  expect(prevented(document.body, init)).toBe(false);
});

test.each([
  ["Ctrl+C", { key: "c", ctrlKey: true }],
  ["Ctrl+V", { key: "v", ctrlKey: true }],
  ["Ctrl+X", { key: "x", ctrlKey: true }],
  ["Ctrl+Z", { key: "z", ctrlKey: true }],
  ["Ctrl+A", { key: "a", ctrlKey: true }],
  ["a letter", { key: "r" }],
  ["a letter with Shift", { key: "P", shiftKey: true }],
  ["Ctrl+Shift+P", { key: "P", ctrlKey: true, shiftKey: true }],
  ["Ctrl+Shift+F", { key: "F", ctrlKey: true, shiftKey: true }],
  ["Alt+F5", { key: "F5", altKey: true }],
  ["Meta+R", { key: "r", metaKey: true }],
  ["F4", { key: "F4" }],
] as [string, KeyboardEventInit][])("on other platforms %s is never prevented", (_name, init) => {
  setPlatformForTest("other");
  render(<Host />);
  expect(prevented(document.body, init)).toBe(false);
});

test("the guard goes away with the component", () => {
  setPlatformForTest("other");
  const { unmount } = render(<Host />);
  unmount();
  expect(prevented(document.body, { key: "F5" })).toBe(false);
});

test("a key a component already handled is still skipped by the shortcuts", () => {
  setPlatformForTest("other");
  const stash = vi.fn();
  render(<Host handlers={{ stash }} />);
  const handler = (e: Event) => e.preventDefault();
  document.body.addEventListener("keydown", handler);
  fireEvent.keyDown(document.body, { key: "S", ctrlKey: true, shiftKey: true });
  expect(stash).not.toHaveBeenCalled();
});

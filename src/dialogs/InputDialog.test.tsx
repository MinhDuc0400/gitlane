// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import { usePrompt, type PromptSpec, type PromptValues } from "./InputDialog";

afterEach(cleanup);

let ask: (spec: PromptSpec) => Promise<PromptValues | null>;
function Harness() {
  const { prompt, host } = usePrompt();
  ask = prompt;
  return host;
}

/** Opens the prompt and returns what it will resolve to. */
function open(spec: Partial<PromptSpec> = {}) {
  cleanup();
  render(<Harness />);
  let result: Promise<PromptValues | null>;
  act(() => {
    result = ask({
      title: "Create branch",
      fields: [{ name: "name", label: "Branch name" }],
      checkbox: { name: "checkout", label: "Check out", initial: true },
      okLabel: "Create",
      ...spec,
    });
  });
  return result!;
}

const input = () => screen.getByLabelText("Branch name") as HTMLInputElement;
const ok = () => screen.getByRole("button", { name: "Create" }) as HTMLButtonElement;

test("the first field is focused and Enter submits trimmed values with the checkbox", async () => {
  const result = open();
  expect(document.activeElement).toBe(input());
  fireEvent.change(input(), { target: { value: "  topic/x  " } });
  fireEvent.keyDown(input(), { key: "Enter" });
  expect(await result).toEqual({ name: "topic/x", checkout: true });
  expect(screen.queryByRole("dialog")).toBeNull();
});

test("the checkbox value is returned as toggled", async () => {
  const result = open();
  fireEvent.change(input(), { target: { value: "a" } });
  fireEvent.click(screen.getByLabelText("Check out"));
  fireEvent.click(ok());
  expect(await result).toEqual({ name: "a", checkout: false });
});

test("Escape and Cancel resolve null", async () => {
  const esc = open();
  fireEvent.keyDown(input(), { key: "Escape" });
  expect(await esc).toBeNull();
  const cancel = open();
  fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
  expect(await cancel).toBeNull();
});

test("OK is disabled while a required field is blank, and Enter does nothing", async () => {
  const result = open();
  expect(ok().disabled).toBe(true);
  fireEvent.change(input(), { target: { value: "   " } });
  expect(ok().disabled).toBe(true);
  fireEvent.keyDown(input(), { key: "Enter" });
  expect(screen.getByRole("dialog")).toBeTruthy();
  fireEvent.change(input(), { target: { value: "x" } });
  expect(ok().disabled).toBe(false);
  fireEvent.click(ok());
  expect((await result)?.name).toBe("x");
});

test("an optional field may stay blank; initial values are prefilled", async () => {
  const result = open({ checkbox: undefined, fields: [{ name: "message", label: "Message", optional: true }] });
  expect(ok().disabled).toBe(false);
  fireEvent.click(ok());
  expect(await result).toEqual({ message: "" });

  const prefilled = open({ checkbox: undefined, fields: [{ name: "name", label: "Branch name", initial: "main" }] });
  expect(input().value).toBe("main");
  fireEvent.click(ok());
  expect(await prefilled).toEqual({ name: "main" });
});

test("a multiline field keeps inner newlines, trims the ends and Enter does not submit", async () => {
  const result = open({ checkbox: undefined, fields: [{ name: "body", label: "Branch name", multiline: true }] });
  const area = screen.getByLabelText("Branch name");
  fireEvent.change(area, { target: { value: "\n one\n\n two \n" } });
  fireEvent.keyDown(area, { key: "Enter" });
  expect(screen.getByRole("dialog")).toBeTruthy();
  fireEvent.click(ok());
  expect(await result).toEqual({ body: "one\n\n two" });
});

test("Enter during an IME composition does not submit", async () => {
  const result = open();
  fireEvent.change(input(), { target: { value: "viet" } });
  fireEvent.keyDown(input(), { key: "Enter", isComposing: true });
  fireEvent.keyDown(input(), { key: "Enter", keyCode: 229 });
  expect(screen.getByRole("dialog")).toBeTruthy();
  fireEvent.keyDown(input(), { key: "Enter" });
  expect((await result)?.name).toBe("viet");
});

test("dialog_tab_is_trapped", () => {
  void open({ fields: [{ name: "name", label: "Branch name" }, { name: "start", label: "Start", optional: true }] });
  fireEvent.change(input(), { target: { value: "a" } });
  // Tab from the last control returns to the first; Shift+Tab from the first goes to the last.
  ok().focus();
  fireEvent.keyDown(ok(), { key: "Tab" });
  expect(document.activeElement).toBe(input());
  fireEvent.keyDown(input(), { key: "Tab", shiftKey: true });
  expect(document.activeElement).toBe(ok());
  // A disabled OK is skipped: Cancel is then the last control.
  fireEvent.change(input(), { target: { value: "" } });
  const cancel = screen.getByRole("button", { name: "Cancel" });
  cancel.focus();
  fireEvent.keyDown(cancel, { key: "Tab" });
  expect(document.activeElement).toBe(input());
  // Tab between the middle controls is left to the browser.
  const start = screen.getByLabelText("Start");
  start.focus();
  const ev = new KeyboardEvent("keydown", { key: "Tab", bubbles: true, cancelable: true });
  start.dispatchEvent(ev);
  expect(ev.defaultPrevented).toBe(false);
  expect(document.activeElement).toBe(start);
});

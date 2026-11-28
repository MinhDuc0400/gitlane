// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import type { RebasePlan, TodoItem } from "../types";
import { useRebaseEditor } from "./RebaseEditor";

afterEach(cleanup);

const commit = (c: string) => ({ sha: c.repeat(40), summary: `${c} summary`, message: `${c.toUpperCase()} msg`, author: "a", time: 0 });
const plan: RebasePlan = { base: "0".repeat(40), head: "c".repeat(40), branch: "topic", commits: [commit("a"), commit("b"), commit("c")] };

let openEditor: (p: RebasePlan) => Promise<TodoItem[] | null>;
function Harness() {
  const e = useRebaseEditor();
  openEditor = e.openEditor;
  return e.host;
}
function open() {
  cleanup();
  render(<Harness />);
  let result: Promise<TodoItem[] | null>;
  act(() => {
    result = openEditor(plan);
  });
  return result!;
}
const items = () => screen.getAllByRole("listitem");
const order = () => items().map((li) => within(li).getByText(/ summary$/).textContent);
const start = () => screen.getByRole("button", { name: "Start rebase" }) as HTMLButtonElement;
const action = (c: string) => screen.getByLabelText(`Action for ${c.repeat(7)}`) as HTMLSelectElement;

test("renders the title, note and one row per commit, newest first", () => {
  open();
  expect(screen.getByRole("dialog", { name: "Interactive rebase of topic" })).toBeTruthy();
  expect(screen.getByText("Newest at top. Squash and fixup combine a commit into the one below it.")).toBeTruthy();
  expect(order()).toEqual(["c summary", "b summary", "a summary"]);
  expect(screen.getByText("ccccccc")).toBeTruthy();
});

test("Alt+Up and Alt+Down reorder the focused row", () => {
  open();
  fireEvent.keyDown(items()[1], { key: "ArrowUp", altKey: true });
  expect(order()).toEqual(["b summary", "c summary", "a summary"]);
  fireEvent.keyDown(items()[0], { key: "ArrowDown", altKey: true });
  expect(order()).toEqual(["c summary", "b summary", "a summary"]);
  fireEvent.keyDown(items()[0], { key: "ArrowUp", altKey: true });
  expect(order()).toEqual(["c summary", "b summary", "a summary"]);
});

test("dragging a row onto another reorders", () => {
  open();
  const handles = screen.getAllByLabelText("Drag to reorder");
  fireEvent.dragStart(handles[0]);
  fireEvent.dragOver(items()[2]);
  fireEvent.drop(items()[2]);
  fireEvent.dragEnd(handles[0]);
  expect(order()).toEqual(["b summary", "a summary", "c summary"]);
});

test("choosing Squash shows the combined message box; Reword shows a message box", () => {
  open();
  expect(screen.queryByLabelText("Combined message")).toBeNull();
  fireEvent.change(action("b"), { target: { value: "Squash" } });
  expect((screen.getByLabelText("Combined message") as HTMLTextAreaElement).value).toBe("A msg\n\nB msg");
  fireEvent.change(action("c"), { target: { value: "Reword" } });
  expect((screen.getByLabelText("Message") as HTMLTextAreaElement).value).toBe("C msg");
});

test("dropped rows are struck through", () => {
  open();
  fireEvent.change(action("b"), { target: { value: "Drop" } });
  expect(items()[1].className).toContain("dropped");
});

test("Start resolves with the todo, oldest first", async () => {
  const result = open();
  fireEvent.change(action("b"), { target: { value: "Squash" } });
  fireEvent.change(screen.getByLabelText("Combined message"), { target: { value: "both" } });
  fireEvent.click(start());
  expect(await result).toEqual([
    { sha: "a".repeat(40), action: "Pick", message: "both" },
    { sha: "b".repeat(40), action: "Squash", message: null },
    { sha: "c".repeat(40), action: "Pick", message: null },
  ]);
  expect(screen.queryByRole("dialog")).toBeNull();
});

test("Esc and Cancel resolve null", async () => {
  const esc = open();
  fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape" });
  expect(await esc).toBeNull();
  const cancel = open();
  fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
  expect(await cancel).toBeNull();
});

test("Start is disabled with the problem text when the bottom row is Squash", () => {
  open();
  fireEvent.change(action("a"), { target: { value: "Squash" } });
  expect(start().disabled).toBe(true);
  expect(screen.getByText(/oldest kept commit can't be squashed/)).toBeTruthy();
  fireEvent.change(action("a"), { target: { value: "Pick" } });
  expect(start().disabled).toBe(false);
});

test("a second open cancels the first", async () => {
  const first = open();
  let second: Promise<TodoItem[] | null>;
  act(() => {
    second = openEditor(plan);
  });
  expect(await first).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
  expect(await second!).toBeNull();
});

test("a Reword head with a squash shows only the combined box", () => {
  open();
  fireEvent.change(action("b"), { target: { value: "Squash" } });
  fireEvent.change(action("a"), { target: { value: "Reword" } });
  expect(screen.queryByLabelText("Message")).toBeNull();
  const box = screen.getByLabelText("Combined message") as HTMLTextAreaElement;
  expect(box.value).toBe("A msg\n\nB msg");
  expect(document.querySelectorAll(`[id="rebase-msg-${"a".repeat(40)}"]`).length).toBe(1);
});

test("the dialog takes focus on open, so Esc works without clicking first", async () => {
  const result = open();
  expect(document.activeElement).toBe(items()[0]);
  fireEvent.keyDown(document.activeElement!, { key: "Escape" });
  expect(await result).toBeNull();
});

test("Esc during an IME composition does not cancel", () => {
  open();
  fireEvent.keyDown(document.activeElement!, { key: "Escape", isComposing: true });
  fireEvent.keyDown(document.activeElement!, { key: "Escape", keyCode: 229 });
  expect(screen.getByRole("dialog")).toBeTruthy();
});

const box = (name: string) => screen.getByLabelText(name) as HTMLTextAreaElement;

test("a combined message typed for one group is replaced when the group changes", () => {
  open();
  fireEvent.change(action("b"), { target: { value: "Squash" } });
  fireEvent.change(box("Combined message"), { target: { value: "typed" } });
  // c joins the group: the box shows the fresh combined message.
  fireEvent.change(action("c"), { target: { value: "Squash" } });
  expect(box("Combined message").value).toBe("A msg\n\nB msg\n\nC msg");
  fireEvent.change(box("Combined message"), { target: { value: "typed again" } });
  // Moving c below b (still both squashed into a) changes the order: fresh again.
  fireEvent.keyDown(items()[0], { key: "ArrowDown", altKey: true });
  expect(order()).toEqual(["b summary", "c summary", "a summary"]);
  expect(box("Combined message").value).toBe("A msg\n\nC msg\n\nB msg");
});

test("a Reword's typed text does not carry into the combined box when a squash joins", () => {
  open();
  fireEvent.change(action("a"), { target: { value: "Reword" } });
  fireEvent.change(box("Message"), { target: { value: "reworded" } });
  fireEvent.change(action("b"), { target: { value: "Squash" } });
  expect(screen.queryByLabelText("Message")).toBeNull();
  expect(box("Combined message").value).toBe("A msg\n\nB msg");
});

test("dialog_tab_is_trapped", () => {
  void open();
  // The first row still takes focus on open.
  expect(document.activeElement).toBe(items()[0]);
  fireEvent.keyDown(items()[0], { key: "Tab", shiftKey: true });
  expect(document.activeElement).toBe(start());
  fireEvent.keyDown(start(), { key: "Tab" });
  expect(document.activeElement).toBe(items()[0]);
});

// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";

vi.mock("../api", () => ({ commitDetails: vi.fn() }));

import * as api from "../api";
import { CommitBox } from "./CommitBox";

let n = 0;
const fresh = () => `/root-${++n}`; // drafts are kept per root for the app's lifetime

beforeEach(() => vi.resetAllMocks());
afterEach(cleanup);

const summary = () => screen.getByPlaceholderText("Summary") as HTMLInputElement;
const description = () => screen.getByPlaceholderText("Description") as HTMLTextAreaElement;
const button = () => screen.getByRole("button", { name: /Commit changes|Amend previous commit/ });
const box = (over: Partial<Parameters<typeof CommitBox>[0]> = {}) => (
  <CommitBox root={fresh()} head="h" stagedCount={2} busy={false} onCommit={vi.fn(async () => true)} {...over} />
);

test("disabled without a summary, while busy, and with nothing staged", () => {
  const root = fresh();
  const { rerender } = render(box({ root }));
  expect(button()).toBeDisabled();
  fireEvent.change(summary(), { target: { value: "Sum" } });
  expect(button()).toBeEnabled();
  expect(button()).toHaveTextContent("Commit changes to 2 files");
  rerender(box({ root, busy: true }));
  expect(button()).toBeDisabled();
  rerender(box({ root, stagedCount: 0 }));
  expect(button()).toBeDisabled();
});

test("amend with nothing staged is allowed and renames the button", () => {
  render(box({ stagedCount: 0 }));
  fireEvent.change(summary(), { target: { value: "Sum" } });
  fireEvent.click(screen.getByLabelText("Amend previous commit"));
  expect(button()).toHaveTextContent("Amend previous commit");
  expect(button()).toBeEnabled();
});

test("cmd+enter commits summary and description", () => {
  const onCommit = vi.fn(async () => true);
  render(box({ onCommit }));
  fireEvent.change(summary(), { target: { value: "Sum" } });
  fireEvent.change(description(), { target: { value: "Body" } });
  fireEvent.keyDown(description(), { key: "Enter", metaKey: true });
  expect(onCommit).toHaveBeenCalledWith("Sum\n\nBody", false);
});

test("a blank description adds nothing to the message", () => {
  const onCommit = vi.fn(async () => true);
  render(box({ onCommit }));
  fireEvent.change(summary(), { target: { value: "Sum" } });
  fireEvent.change(description(), { target: { value: "  \n" } });
  fireEvent.click(button());
  expect(onCommit).toHaveBeenCalledWith("Sum", false);
});

test("ticking amend with an empty summary prefills from the head commit", async () => {
  vi.mocked(api.commitDetails).mockResolvedValue({ message: "Old summary\n\nOld body\n" } as never);
  render(box({ head: "abc" }));
  fireEvent.click(screen.getByLabelText("Amend previous commit"));
  await waitFor(() => expect(summary().value).toBe("Old summary"));
  expect(description().value).toBe("Old body");
  expect(api.commitDetails).toHaveBeenCalledWith(expect.any(String), "abc");
});

test("amend does not overwrite a typed summary", async () => {
  render(box());
  fireEvent.change(summary(), { target: { value: "Mine" } });
  fireEvent.click(screen.getByLabelText("Amend previous commit"));
  await act(async () => {});
  expect(api.commitDetails).not.toHaveBeenCalled();
  expect(summary().value).toBe("Mine");
});

test("success clears the message, failure keeps it", async () => {
  const onCommit = vi.fn().mockResolvedValueOnce(false).mockResolvedValueOnce(true);
  render(box({ onCommit }));
  fireEvent.change(summary(), { target: { value: "Sum" } });
  fireEvent.change(description(), { target: { value: "Body" } });
  fireEvent.click(button());
  await act(async () => {});
  expect(summary().value).toBe("Sum");
  expect(description().value).toBe("Body");
  fireEvent.click(button());
  await waitFor(() => expect(summary().value).toBe(""));
  expect(description().value).toBe("");
});

test("the draft survives a remount for the same root", () => {
  const root = fresh();
  const first = render(box({ root }));
  fireEvent.change(summary(), { target: { value: "Draft" } });
  first.unmount();
  render(box({ root }));
  expect(summary().value).toBe("Draft");
});

test("a commit that finishes after the box unmounted still clears the draft", async () => {
  const root = fresh();
  let finish!: (ok: boolean) => void;
  const onCommit = vi.fn(() => new Promise<boolean>((r) => (finish = r)));
  const first = render(box({ root, onCommit }));
  fireEvent.change(summary(), { target: { value: "Sum" } });
  fireEvent.click(button());
  first.unmount();
  await act(async () => finish(true));
  render(box({ root }));
  expect(summary().value).toBe("");
});

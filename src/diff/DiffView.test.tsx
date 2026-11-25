// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { FileChange, FileDiff } from "../types";

vi.mock("../api", () => ({ fileDiff: vi.fn() }));
import * as api from "../api";
import { DiffView } from "./DiffView";

const clientHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientHeight");
beforeEach(() => {
  vi.resetAllMocks();
  localStorage.clear();
  Object.defineProperty(HTMLElement.prototype, "clientHeight", {
    configurable: true,
    get() {
      return (this as HTMLElement).classList.contains("diff-scroll") ? 360 : 0;
    },
  });
});
afterEach(() => {
  cleanup();
  if (clientHeight) Object.defineProperty(HTMLElement.prototype, "clientHeight", clientHeight);
});

const file: FileChange = { path: "src/a.ts", old_path: null, status: "Modified", additions: 1, deletions: 1, binary: false };
const diff = (over: Partial<FileDiff> = {}): FileDiff => ({
  path: "src/a.ts",
  old_path: null,
  binary: false,
  too_large: null,
  hunks: [
    {
      header: "@@ -1,2 +1,2 @@",
      old_start: 1,
      old_lines: 2,
      new_start: 1,
      new_lines: 2,
      lines: [
        { kind: "Context", old_no: 1, new_no: 1, text: "keep", no_eol: false },
        { kind: "Del", old_no: 2, new_no: null, text: "old line", no_eol: false },
        { kind: "Add", old_no: null, new_no: 2, text: "new line", no_eol: false },
      ],
    },
  ],
  ...over,
});
const view = (onClose = vi.fn()) =>
  render(<DiffView root="/r" sha={"a".repeat(40)} parent={null} file={file} onClose={onClose} />);

test("too_large shows Load anyway, which re-requests with force", async () => {
  vi.mocked(api.fileDiff)
    .mockResolvedValueOnce(diff({ too_large: { lines: 9000, bytes: 0 }, hunks: [] }))
    .mockResolvedValueOnce(diff());
  view();
  expect(await screen.findByText("Large diff (9000 lines) not shown")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Load anyway" }));
  expect(await screen.findByText("new line")).toBeInTheDocument();
  expect(api.fileDiff).toHaveBeenLastCalledWith("/r", "a".repeat(40), null, "src/a.ts", null, false, true);
});

test("a huge one-line file reports its size, not its line count", async () => {
  vi.mocked(api.fileDiff).mockResolvedValue(
    diff({ too_large: { lines: 2, bytes: 2 * 1024 * 1024 }, hunks: [] }),
  );
  view();
  expect(await screen.findByText("Large diff (2.0 MB) not shown")).toBeInTheDocument();
});

test("binary files are not shown", async () => {
  vi.mocked(api.fileDiff).mockResolvedValue(diff({ binary: true, hunks: [] }));
  view();
  expect(await screen.findByText("Binary file not shown")).toBeInTheDocument();
});

test("Split renders two columns and the choice is remembered", async () => {
  vi.mocked(api.fileDiff).mockResolvedValue(diff());
  const { container } = view();
  await screen.findByText("new line");
  expect(container.querySelectorAll(".diff-cell").length).toBe(0);
  fireEvent.click(screen.getByRole("button", { name: "Split" }));
  expect(container.querySelectorAll(".diff-cell.left").length).toBeGreaterThan(0);
  expect(container.querySelectorAll(".diff-cell.right").length).toBeGreaterThan(0);
  expect(localStorage.getItem("gitlane.diff.mode")).toBe("split");
});

test("ignore whitespace re-requests and is remembered", async () => {
  vi.mocked(api.fileDiff).mockResolvedValue(diff());
  view();
  await screen.findByText("new line");
  fireEvent.click(screen.getByRole("checkbox", { name: "Ignore whitespace" }));
  await waitFor(() =>
    expect(api.fileDiff).toHaveBeenLastCalledWith("/r", "a".repeat(40), null, "src/a.ts", null, true, false),
  );
  expect(localStorage.getItem("gitlane.diff.ignoreWhitespace")).toBe("1");
});

test("Esc and the close button call onClose, but Esc in an input does not", async () => {
  vi.mocked(api.fileDiff).mockResolvedValue(diff());
  const onClose = vi.fn();
  view(onClose);
  await screen.findByText("new line");
  const input = document.createElement("input");
  document.body.appendChild(input);
  fireEvent.keyDown(input, { key: "Escape" });
  expect(onClose).not.toHaveBeenCalled();
  input.remove();
  fireEvent.keyDown(window, { key: "Escape" });
  expect(onClose).toHaveBeenCalledTimes(1);
  fireEvent.click(screen.getByRole("button", { name: "Close diff" }));
  expect(onClose).toHaveBeenCalledTimes(2);
});

test("Esc closes the diff even while the Ignore whitespace checkbox has focus", async () => {
  vi.mocked(api.fileDiff).mockResolvedValue(diff());
  const onClose = vi.fn();
  view(onClose);
  await screen.findByText("new line");
  const box = screen.getByRole("checkbox");
  box.focus();
  fireEvent.keyDown(box, { key: "Escape" });
  expect(onClose).toHaveBeenCalledTimes(1);
});

test("errors are shown verbatim", async () => {
  vi.mocked(api.fileDiff).mockRejectedValue("fatal: bad object");
  view();
  expect(await screen.findByRole("alert")).toHaveTextContent("fatal: bad object");
});

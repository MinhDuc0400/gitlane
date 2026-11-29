// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";

vi.mock("../api", () => ({ fileHistory: vi.fn(), fileBlame: vi.fn() }));
vi.mock("../menu", () => ({ showContextMenu: vi.fn() }));

import * as api from "../api";
import { FileView, type FileViewState } from "./FileView";

beforeEach(() => {
  vi.resetAllMocks();
  vi.mocked(api.fileHistory).mockResolvedValue({
    commits: [
      { sha: "1".repeat(40), summary: "first", author: "Ada", time: 1_700_000_000, path: "src/a.ts", status: "M", old_path: null },
    ],
    more: false,
  });
});
afterEach(cleanup);

function setup(state: FileViewState) {
  const props = { onMode: vi.fn(), onClose: vi.fn(), onShowCommit: vi.fn(), onOpenDiff: vi.fn() };
  render(<FileView root="/r" state={state} {...props} />);
  return props;
}

test("the header names the file and the revision, and Close calls onClose", async () => {
  const props = setup({ path: "src/a.ts", rev: "abcdef1".padEnd(40, "0"), mode: "history" });
  expect(screen.getByText("src/a.ts")).toBeInTheDocument();
  expect(screen.getByText(/abcdef1/)).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Close file view" }));
  expect(props.onClose).toHaveBeenCalled();
  expect(await screen.findByText("first")).toBeInTheDocument();
});

test("the working copy has no revision to name", async () => {
  setup({ path: "src/a.ts", rev: null, mode: "history" });
  expect(screen.getByText(/working copy/i)).toBeInTheDocument();
  await screen.findByText("first");
  expect(api.fileHistory).toHaveBeenCalledWith("/r", "src/a.ts", null, 0);
});

test("history mode lists the commits; the switch marks History as pressed", async () => {
  setup({ path: "src/a.ts", rev: null, mode: "history" });
  expect(await screen.findByText("first")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "History" })).toHaveAttribute("aria-pressed", "true");
  expect(screen.getByRole("button", { name: "Blame" })).toHaveAttribute("aria-pressed", "false");
  expect(screen.queryByTestId("blame-slot")).toBeNull();
});

test("blame mode shows the blame of the file at the revision instead of the list", async () => {
  const rev = "3".repeat(40);
  vi.mocked(api.fileBlame).mockResolvedValue({
    chunks: [{ sha: rev, start: 1, count: 1, author: "Ada", time: 1_700_000_000, summary: "s", path: "src/a.ts", boundary: false, uncommitted: false }],
    lines: ["let x = 1;"],
    too_large: false,
    binary: false,
  });
  const props = setup({ path: "src/a.ts", rev, mode: "blame" });
  expect(await screen.findByText("let x = 1;")).toBeInTheDocument();
  expect(api.fileBlame).toHaveBeenCalledWith("/r", "src/a.ts", rev);
  expect(screen.queryByRole("listbox")).toBeNull();
  expect(screen.getByRole("button", { name: "Blame" })).toHaveAttribute("aria-pressed", "true");
  expect(api.fileHistory).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "3333333" }));
  expect(props.onShowCommit).toHaveBeenCalledWith(rev);
});

test("the switch asks for the other mode on the same file and revision", () => {
  const rev = "2".repeat(40);
  const props = setup({ path: "src/a.ts", rev, mode: "history" });
  fireEvent.click(screen.getByRole("button", { name: "Blame" }));
  expect(props.onMode).toHaveBeenCalledWith({ path: "src/a.ts", rev, mode: "blame" });
});

test("History and Blame pass the list's actions through", async () => {
  const props = setup({ path: "src/a.ts", rev: null, mode: "history" });
  fireEvent.click(await screen.findByText("first"));
  expect(props.onOpenDiff).toHaveBeenCalledWith("1".repeat(40), "src/a.ts");
});

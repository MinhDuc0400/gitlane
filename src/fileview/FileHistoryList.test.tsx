// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { FileCommit } from "../types";

vi.mock("../api", () => ({ fileHistory: vi.fn() }));
vi.mock("../menu", () => ({ showContextMenu: vi.fn() }));

import * as api from "../api";
import { showContextMenu } from "../menu";
import { FileHistoryList } from "./FileHistoryList";

beforeEach(() => {
  vi.resetAllMocks();
  vi.mocked(showContextMenu).mockResolvedValue(undefined);
});
afterEach(cleanup);

const sha = (c: string) => c.repeat(40);
const commit = (c: string, over: Partial<FileCommit> = {}): FileCommit => ({
  sha: sha(c),
  summary: `subject ${c}`,
  author: "Ada",
  time: 1_700_000_000,
  path: "src/a.ts",
  status: "M",
  old_path: null,
  ...over,
});

function setup(commits: FileCommit[], more = false, rev: string | null = null) {
  vi.mocked(api.fileHistory).mockResolvedValue({ commits, more });
  const props = { onOpenDiff: vi.fn(), onShowCommit: vi.fn(), onMode: vi.fn() };
  render(<FileHistoryList root="/r" path="src/a.ts" rev={rev} {...props} />);
  return props;
}

test("rows show author, subject, short sha and a date", async () => {
  setup([commit("1"), commit("2", { author: "Bob" })]);
  expect(await screen.findByText("subject 1")).toBeInTheDocument();
  expect(screen.getByText("subject 2")).toBeInTheDocument();
  expect(screen.getByText("Bob")).toBeInTheDocument();
  expect(screen.getByText("1111111")).toBeInTheDocument();
  expect(screen.getAllByRole("option")).toHaveLength(2);
  expect(screen.getAllByText(/^\d{4}-\d{2}-\d{2} \d{2}:\d{2}$/)).toHaveLength(2);
  expect(api.fileHistory).toHaveBeenCalledWith("/r", "src/a.ts", null, 0);
});

test("a rename shows an R badge with the old name", async () => {
  setup([commit("1", { status: "R", old_path: "src/old.ts" })]);
  const badge = await screen.findByText("R");
  expect(badge).toHaveAccessibleName("Renamed from src/old.ts");
  expect(screen.getByText("src/old.ts")).toBeInTheDocument();
});

test("no history shows a message", async () => {
  setup([]);
  expect(await screen.findByText("No history for this file.")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Load more" })).toBeNull();
});

test("Load more appears when there are more rows and appends the next page", async () => {
  vi.mocked(api.fileHistory)
    .mockResolvedValueOnce({ commits: [commit("1")], more: true })
    .mockResolvedValueOnce({ commits: [commit("2")], more: false });
  render(<FileHistoryList root="/r" path="src/a.ts" rev={null} onOpenDiff={vi.fn()} onShowCommit={vi.fn()} onMode={vi.fn()} />);
  fireEvent.click(await screen.findByRole("button", { name: "Load more" }));
  expect(await screen.findByText("subject 2")).toBeInTheDocument();
  expect(screen.getByText("subject 1")).toBeInTheDocument();
  expect(api.fileHistory).toHaveBeenLastCalledWith("/r", "src/a.ts", null, 1);
  expect(screen.queryByRole("button", { name: "Load more" })).toBeNull();
});

test("an error shows in an alert", async () => {
  vi.mocked(api.fileHistory).mockRejectedValue("fatal: bad object");
  render(<FileHistoryList root="/r" path="src/a.ts" rev={null} onOpenDiff={vi.fn()} onShowCommit={vi.fn()} onMode={vi.fn()} />);
  expect(await screen.findByRole("alert")).toHaveTextContent("fatal: bad object");
});

test("clicking a row, or Enter on a focused row, opens that commit's diff of the row's path", async () => {
  const props = setup([commit("1"), commit("2", { path: "src/older-name.ts" })]);
  fireEvent.click(await screen.findByText("subject 1"));
  expect(props.onOpenDiff).toHaveBeenLastCalledWith(sha("1"), "src/a.ts");
  const second = screen.getAllByRole("option")[1];
  second.focus();
  expect(second).toHaveFocus();
  fireEvent.keyDown(second, { key: "Enter" });
  expect(props.onOpenDiff).toHaveBeenLastCalledWith(sha("2"), "src/older-name.ts");
  expect(props.onOpenDiff).toHaveBeenCalledTimes(2);
});

test("the row menu offers Show in graph and Blame at this commit with the row's own path", async () => {
  const props = setup([commit("1", { path: "src/renamed.ts" })]);
  fireEvent.contextMenu(await screen.findByText("subject 1"));
  await waitFor(() => expect(showContextMenu).toHaveBeenCalled());
  const items = vi.mocked(showContextMenu).mock.calls[0][0];
  expect(items.map((i) => i.label)).toEqual(["Show in graph", "Blame at this commit"]);
  items[0].action!();
  expect(props.onShowCommit).toHaveBeenCalledWith(sha("1"));
  items[1].action!();
  expect(props.onMode).toHaveBeenCalledWith({ path: "src/renamed.ts", rev: sha("1"), mode: "blame" });
});

test("a menu that fails to open is reported in an alert", async () => {
  setup([commit("1")]);
  vi.mocked(showContextMenu).mockRejectedValue("no menu");
  fireEvent.contextMenu(await screen.findByText("subject 1"));
  expect(await screen.findByRole("alert")).toHaveTextContent("no menu");
});

// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { Operation } from "../types";

vi.mock("@tauri-apps/plugin-dialog", () => ({ ask: vi.fn() }));
import { ask } from "@tauri-apps/plugin-dialog";
import { OperationBanner } from "./OperationBanner";

const op = (over: Partial<Operation>): Operation => ({ kind: "Merge", step: null, total: null, head_name: null, ...over });
const handlers = () => ({ onContinue: vi.fn(), onSkip: vi.fn(), onAbort: vi.fn() });

beforeEach(() => vi.mocked(ask).mockReset());
afterEach(cleanup);

test("titles per kind", () => {
  const cases: [Operation, string][] = [
    [op({ kind: "Rebase", step: 2, total: 5, head_name: "feature" }), "Rebase in progress (step 2 of 5) on feature"],
    [op({ kind: "Merge" }), "Merge in progress"],
    [op({ kind: "CherryPick" }), "Cherry-pick in progress"],
    [op({ kind: "Revert" }), "Revert in progress"],
  ];
  for (const [o, text] of cases) {
    render(<OperationBanner op={o} conflicted={0} busy={false} {...handlers()} />);
    expect(screen.getByText(text)).toBeInTheDocument();
    cleanup();
  }
});

test("conflicts show their count and a Resolve… button that calls onResolve", () => {
  const onResolve = vi.fn();
  render(<OperationBanner op={op({})} conflicted={2} busy={false} {...handlers()} onResolve={onResolve} />);
  expect(screen.getByText("2 conflicted files")).toBeInTheDocument();
  expect(screen.queryByText(/your editor or terminal/)).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Resolve…" }));
  expect(onResolve).toHaveBeenCalledTimes(1);
});

test("one conflicted file is singular; no conflicts, no Resolve…", () => {
  const { rerender } = render(<OperationBanner op={op({})} conflicted={1} busy={false} {...handlers()} onResolve={vi.fn()} />);
  expect(screen.getByText("1 conflicted file")).toBeInTheDocument();
  rerender(<OperationBanner op={op({})} conflicted={0} busy={false} {...handlers()} onResolve={vi.fn()} />);
  expect(screen.queryByText(/conflicted/)).toBeNull();
  expect(screen.queryByRole("button", { name: "Resolve…" })).toBeNull();
});

test("no Skip for a merge, Skip for the others", () => {
  const { rerender } = render(<OperationBanner op={op({})} conflicted={0} busy={false} {...handlers()} />);
  expect(screen.queryByRole("button", { name: "Skip…" })).toBeNull();
  rerender(<OperationBanner op={op({ kind: "Rebase" })} conflicted={0} busy={false} {...handlers()} />);
  expect(screen.getByRole("button", { name: "Skip…" })).toBeInTheDocument();
});

test("Continue calls back; buttons are disabled while busy", () => {
  const h = handlers();
  const { rerender } = render(<OperationBanner op={op({ kind: "Revert" })} conflicted={0} busy={false} {...h} />);
  fireEvent.click(screen.getByRole("button", { name: "Continue" }));
  expect(h.onContinue).toHaveBeenCalledTimes(1);
  rerender(<OperationBanner op={op({ kind: "Revert" })} conflicted={0} busy {...h} />);
  for (const name of ["Continue", "Skip…", "Abort…"]) expect(screen.getByRole("button", { name })).toBeDisabled();
});

test("Skip confirms first: declining skips nothing, accepting skips", async () => {
  const h = handlers();
  render(<OperationBanner op={op({ kind: "Rebase" })} conflicted={0} busy={false} {...h} />);
  vi.mocked(ask).mockResolvedValueOnce(false);
  fireEvent.click(screen.getByRole("button", { name: "Skip…" }));
  await vi.waitFor(() => expect(ask).toHaveBeenCalledTimes(1));
  expect(ask).toHaveBeenCalledWith(
    "Skip this commit? Its changes and any conflict resolution you made are discarded.",
    expect.objectContaining({ okLabel: "Skip" }),
  );
  await Promise.resolve();
  expect(h.onSkip).not.toHaveBeenCalled();

  vi.mocked(ask).mockResolvedValueOnce(true);
  fireEvent.click(screen.getByRole("button", { name: "Skip…" }));
  await vi.waitFor(() => expect(h.onSkip).toHaveBeenCalledTimes(1));
});

test("Abort confirms with the operation's label and aborts only when confirmed", async () => {
  const h = handlers();
  render(<OperationBanner op={op({ kind: "CherryPick" })} conflicted={0} busy={false} {...h} />);
  vi.mocked(ask).mockResolvedValueOnce(false);
  fireEvent.click(screen.getByRole("button", { name: "Abort…" }));
  await vi.waitFor(() => expect(ask).toHaveBeenCalledTimes(1));
  expect(ask).toHaveBeenCalledWith(
    "Abort the cherry-pick? Its changes so far are undone.",
    expect.objectContaining({ okLabel: "Abort" }),
  );
  await Promise.resolve();
  expect(h.onAbort).not.toHaveBeenCalled();

  vi.mocked(ask).mockResolvedValueOnce(true);
  fireEvent.click(screen.getByRole("button", { name: "Abort…" }));
  await vi.waitFor(() => expect(h.onAbort).toHaveBeenCalledTimes(1));
});

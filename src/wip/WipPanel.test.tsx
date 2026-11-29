// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi, type Mock } from "vitest";
import type { OpOutcome, RunOp } from "../ops/useOps";
import type { WipFile, WorkingStatus } from "../types";

vi.mock("../api", () => ({ commitDetails: vi.fn(), openInEditor: vi.fn(), revealInFinder: vi.fn() }));
vi.mock("../menu", () => ({ showContextMenu: vi.fn() }));
vi.mock("../dialogs/confirm", () => ({ confirmAction: vi.fn() }));
vi.mock("@tauri-apps/plugin-clipboard-manager", () => ({ writeText: vi.fn() }));

import * as api from "../api";
import { confirmAction } from "../dialogs/confirm";
import { setPlatformForTest } from "../keys/platform";
import { showContextMenu } from "../menu";
import { WipPanel } from "./WipPanel";

const file = (path: string, status: WipFile["status"] = "Modified", old_path: string | null = null): WipFile => ({
  path,
  old_path,
  status,
});
const status = (over: Partial<WorkingStatus> = {}): WorkingStatus => ({
  head: "h",
  branch: "main",
  upstream: null,
  ahead: 0,
  behind: 0,
  staged: [],
  unstaged: [],
  conflicted: [],
  operation: null,
  ...over,
});
const ok: OpOutcome = { ok: true, result: { message: null, restore: null, open_path: null, skipped: false } };

let run: Mock<RunOp>;
beforeEach(() => {
  vi.resetAllMocks();
  run = vi.fn<RunOp>(async () => ok);
  vi.mocked(api.openInEditor).mockResolvedValue(undefined as never);
});
afterEach(cleanup);

const panel = (s: WorkingStatus, root = "/repo", onOpenFile = vi.fn(), onOpenConflict = vi.fn()) =>
  render(
    <WipPanel
      root={root}
      status={s}
      ops={{ run, busy: false }}
      onOpenFile={onOpenFile}
      onOpenConflict={onOpenConflict}
      onError={vi.fn()}
    />,
  );
const section = (name: RegExp) => screen.getByRole("region", { name });

test("sections show their counts; conflicted only when non-empty", () => {
  panel(status({ unstaged: [file("a"), file("b")], staged: [file("c")] }));
  expect(section(/Unstaged \(2\)/)).toBeInTheDocument();
  expect(section(/Staged \(1\)/)).toBeInTheDocument();
  expect(screen.queryByText(/Conflicted/)).toBeNull();
  cleanup();
  panel(status({ conflicted: [file("x", "Conflicted")] }));
  expect(section(/Conflicted \(1\)/)).toBeInTheDocument();
  expect(screen.getByText("Open a file to resolve it")).toBeInTheDocument();
  expect(screen.queryByText(/your editor or terminal/)).toBeNull();
});

test("clicking a conflicted row opens it as a conflict, not a diff", () => {
  const onOpenFile = vi.fn();
  const onOpenConflict = vi.fn();
  const c = file("x.txt", "Conflicted");
  panel(status({ conflicted: [c] }), "/repo", onOpenFile, onOpenConflict);
  fireEvent.click(screen.getByTitle("x.txt"));
  expect(onOpenConflict).toHaveBeenCalledWith(c);
  expect(onOpenFile).not.toHaveBeenCalled();
});

test("Stage on a row stages that path; Stage all stages everything", () => {
  panel(status({ unstaged: [file("src/a.ts")] }));
  fireEvent.click(screen.getByRole("button", { name: "Stage src/a.ts" }));
  expect(run).toHaveBeenCalledWith({ kind: "StageFiles", paths: ["src/a.ts"] });
  fireEvent.click(screen.getByRole("button", { name: "Stage all" }));
  expect(run).toHaveBeenCalledWith({ kind: "StageAll" });
});

test("stage_button_reachable_by_keyboard", () => {
  panel(status({ unstaged: [file("src/a.ts"), file("b")], staged: [file("c")] }));
  const stage = screen.getByRole("button", { name: "Stage src/a.ts" });
  const row = stage.closest(".wip-row") as HTMLElement;
  // The row is in the tab order, and so is its Stage button (not taken out of it).
  expect(row.tabIndex).toBe(0);
  expect(stage.tabIndex).toBe(0);
  row.focus();
  fireEvent.keyDown(row, { key: "Enter" });
  expect(run).toHaveBeenCalledTimes(1);
  expect(run).toHaveBeenLastCalledWith({ kind: "StageFiles", paths: ["src/a.ts"] });
  // Enter on the button itself stages once (the browser clicks it; the row does not repeat it).
  fireEvent.keyDown(stage, { key: "Enter" });
  expect(run).toHaveBeenCalledTimes(1);
  // On a staged row, Enter runs its action: Unstage.
  const staged = screen.getByRole("button", { name: "Unstage c" }).closest(".wip-row") as HTMLElement;
  fireEvent.keyDown(staged, { key: "Enter" });
  expect(run).toHaveBeenLastCalledWith({ kind: "UnstageFiles", paths: ["c"] });
});

test("Unstage and Unstage all", () => {
  panel(status({ staged: [file("a.ts")] }));
  fireEvent.click(screen.getByRole("button", { name: "Unstage a.ts" }));
  expect(run).toHaveBeenCalledWith({ kind: "UnstageFiles", paths: ["a.ts"] });
  fireEvent.click(screen.getByRole("button", { name: "Unstage all" }));
  expect(run).toHaveBeenCalledWith({ kind: "UnstageAll" });
});

test("unstaging a staged rename sends both paths", () => {
  panel(status({ staged: [file("new.ts", "Renamed", "old.ts")] }));
  fireEvent.click(screen.getByRole("button", { name: "Unstage new.ts" }));
  expect(run).toHaveBeenCalledWith({ kind: "UnstageFiles", paths: ["new.ts", "old.ts"] });
});

test("discard runs only after the confirmation resolves true", async () => {
  vi.mocked(confirmAction).mockResolvedValueOnce(false).mockResolvedValueOnce(true);
  panel(status({ unstaged: [file("a.ts")] }));
  vi.mocked(showContextMenu).mockImplementation(async () => {});
  const discard = async () => {
    fireEvent.contextMenu(screen.getByTitle("a.ts"));
    const items = vi.mocked(showContextMenu).mock.calls[vi.mocked(showContextMenu).mock.calls.length - 1][0];
    items.find((i) => i.label === "Discard changes…")!.action!();
  };
  await discard();
  await waitFor(() => expect(confirmAction).toHaveBeenCalledTimes(1));
  expect(confirmAction).toHaveBeenCalledWith("Discard changes to a.ts? This can't be undone.", "Discard");
  expect(run).not.toHaveBeenCalled();
  await discard();
  await waitFor(() => expect(run).toHaveBeenCalledWith({ kind: "DiscardFiles", paths: ["a.ts"] }));
});

test("Discard all confirms with the untracked count, then runs DiscardAll", async () => {
  vi.mocked(confirmAction).mockResolvedValueOnce(true);
  panel(status({ unstaged: [file("a.ts"), file("n1", "Untracked"), file("n2", "Untracked")] }));
  fireEvent.click(screen.getByRole("button", { name: "Discard all…" }));
  await waitFor(() => expect(run).toHaveBeenCalledWith({ kind: "DiscardAll" }));
  expect(confirmAction).toHaveBeenCalledWith(
    "Discard all unstaged changes and delete 2 untracked files? Staged changes are kept. This can't be undone.",
    "Discard",
  );
});

test("the context menu offers editor, Finder, copy path, and discard only for unstaged files", () => {
  vi.mocked(showContextMenu).mockImplementation(async () => {});
  panel(status({ unstaged: [file("u.ts")], staged: [file("s.ts")] }));
  fireEvent.contextMenu(screen.getByTitle("u.ts"));
  const labels = (i: number) => vi.mocked(showContextMenu).mock.calls[i][0].map((m) => m.label);
  expect(labels(0)).toEqual(["Open in editor", "Reveal in Finder", "Copy path", "Discard changes…"]);
  fireEvent.contextMenu(screen.getByTitle("s.ts"));
  expect(labels(1)).toEqual(["Open in editor", "Reveal in Finder", "Copy path"]);
  vi.mocked(showContextMenu).mock.calls[1][0][0].action!();
  expect(api.openInEditor).toHaveBeenCalledWith("/repo/s.ts");
});

test("on Windows the context menu joins with backslashes and says Show in Explorer", () => {
  setPlatformForTest("other");
  vi.mocked(showContextMenu).mockImplementation(async () => {});
  vi.mocked(api.revealInFinder).mockResolvedValue(undefined);
  panel(status({ unstaged: [file("src/u.ts")] }), String.raw`C:\Users\x\repo`);
  fireEvent.contextMenu(screen.getByTitle("src/u.ts"));
  const items = vi.mocked(showContextMenu).mock.calls[0][0];
  expect(items.map((m) => m.label)).toEqual(["Open in editor", "Show in Explorer", "Copy path", "Discard changes…"]);
  items[0].action!();
  expect(api.openInEditor).toHaveBeenCalledWith(String.raw`C:\Users\x\repo\src\u.ts`);
  items[1].action!();
  expect(api.revealInFinder).toHaveBeenCalledWith(String.raw`C:\Users\x\repo\src\u.ts`);
});

test("committing runs a streamed Commit op", async () => {
  panel(status({ staged: [file("a.ts")] }));
  fireEvent.change(screen.getByPlaceholderText("Summary"), { target: { value: "Hello" } });
  fireEvent.click(screen.getByRole("button", { name: "Commit changes to 1 file" }));
  await waitFor(() =>
    expect(run).toHaveBeenCalledWith(
      { kind: "Commit", message: "Hello", amend: false },
      { stream: true, label: "Commit" },
    ),
  );
});

test("a commit cancelled after HEAD moved clears the box (the commit exists); a plain cancel keeps it", async () => {
  const point = { label: "commit", before: "b1", after: "a1", branch: "refs/heads/main", mode: "Soft" as const };
  run.mockResolvedValueOnce({ ok: false, error: "Cancelled", cancelled: true, restore: point });
  panel(status({ staged: [file("a.ts")] }));
  const summary = screen.getByPlaceholderText("Summary") as HTMLInputElement;
  fireEvent.change(summary, { target: { value: "Hello" } });
  fireEvent.click(screen.getByRole("button", { name: "Commit changes to 1 file" }));
  await waitFor(() => expect(summary.value).toBe(""));

  run.mockResolvedValueOnce({ ok: false, error: "Cancelled", cancelled: true });
  fireEvent.change(summary, { target: { value: "Again" } });
  fireEvent.click(screen.getByRole("button", { name: "Commit changes to 1 file" }));
  await waitFor(() => expect(run).toHaveBeenCalledTimes(2));
  await new Promise((r) => setTimeout(r, 0));
  expect(summary.value).toBe("Again");
});

test("with onFileView the context menu offers File history and Blame of the working copy", () => {
  vi.mocked(showContextMenu).mockImplementation(async () => {});
  const onFileView = vi.fn();
  render(
    <WipPanel
      root="/repo"
      status={status({ unstaged: [file("u.ts")], staged: [file("s.ts")] })}
      ops={{ run, busy: false }}
      onOpenFile={vi.fn()}
      onOpenConflict={vi.fn()}
      onFileView={onFileView}
      onError={vi.fn()}
    />,
  );
  fireEvent.contextMenu(screen.getByTitle("u.ts"));
  const items = vi.mocked(showContextMenu).mock.calls[0][0];
  expect(items.map((m) => m.label)).toEqual(["Open in editor", "Reveal in Finder", "Copy path", "File history", "Blame", "Discard changes…"]);
  items[3].action!();
  expect(onFileView).toHaveBeenLastCalledWith({ path: "u.ts", rev: null, mode: "history" });
  items[4].action!();
  expect(onFileView).toHaveBeenLastCalledWith({ path: "u.ts", rev: null, mode: "blame" });
  fireEvent.contextMenu(screen.getByTitle("s.ts"));
  expect(vi.mocked(showContextMenu).mock.calls[1][0].map((m) => m.label)).toEqual([
    "Open in editor", "Reveal in Finder", "Copy path", "File history", "Blame",
  ]);
});

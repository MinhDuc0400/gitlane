// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { FileChange, FileDiff, WipFile, WorkingDiff } from "../types";

vi.mock("../api", () => ({ fileDiff: vi.fn(), workingDiff: vi.fn() }));
vi.mock("../dialogs/confirm", () => ({ confirmAction: vi.fn() }));
import * as api from "../api";
import { confirmAction } from "../dialogs/confirm";
import type { OpOutcome } from "../ops/useOps";
import { DiffView, type DiffSource } from "./DiffView";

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
  render(<DiffView root="/r" source={{ kind: "commit", sha: "a".repeat(40), parent: null, file }} onClose={onClose} />);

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

// Esc is the registry's `closeView`, handled in App (App.test.tsx covers it, checkbox focus included).
test("the close button calls onClose", async () => {
  vi.mocked(api.fileDiff).mockResolvedValue(diff());
  const onClose = vi.fn();
  view(onClose);
  await screen.findByText("new line");
  fireEvent.click(screen.getByRole("button", { name: "Close diff" }));
  expect(onClose).toHaveBeenCalledTimes(1);
});

test("errors are shown verbatim", async () => {
  vi.mocked(api.fileDiff).mockRejectedValue("fatal: bad object");
  view();
  expect(await screen.findByRole("alert")).toHaveTextContent("fatal: bad object");
});

// ---- working-copy diffs ----

const wipFile: WipFile = { path: "src/a.ts", old_path: null, status: "Modified" };
const ok: OpOutcome = { ok: true, result: {} as never };
const wipDiff = (over: Partial<WorkingDiff> = {}): WorkingDiff => ({
  ...diff(),
  hash: "h1",
  hunks: [
    {
      header: "@@ -1,4 +1,4 @@",
      old_start: 1,
      old_lines: 4,
      new_start: 1,
      new_lines: 4,
      lines: [
        { kind: "Context", old_no: 1, new_no: 1, text: "keep", no_eol: false },
        { kind: "Del", old_no: 2, new_no: null, text: "old one", no_eol: false },
        { kind: "Add", old_no: null, new_no: 2, text: "new one", no_eol: false },
        { kind: "Add", old_no: null, new_no: 3, text: "new two", no_eol: false },
      ],
    },
  ],
  ...over,
});
const wipView = (opts: { staged?: boolean; run?: ReturnType<typeof vi.fn>; reloadKey?: number; file?: WipFile } = {}) => {
  const source: DiffSource = { kind: "wip", file: opts.file ?? wipFile, staged: opts.staged ?? false };
  const props = (reloadKey?: number) => ({ root: "/r", source, onClose: vi.fn(), run: (opts.run ?? vi.fn().mockResolvedValue(ok)) as never, reloadKey });
  const r = render(<DiffView {...props(opts.reloadKey)} />);
  return { ...r, again: (reloadKey: number) => r.rerender(<DiffView {...props(reloadKey)} />) };
};
const gutter = (text: string) => screen.getByText(text).closest(".diff-row")!.querySelector(".diff-gutter")!;
const patch = (over: object) => ({ kind: "Patch", path: "src/a.ts", hunk: 0, lines: null, hash: "h1", ...over });

test("a WIP diff loads with the staged and untracked flags and labels its side", async () => {
  vi.mocked(api.workingDiff).mockResolvedValue(wipDiff());
  wipView();
  await screen.findByText("new one");
  expect(api.workingDiff).toHaveBeenCalledWith("/r", "src/a.ts", null, false, false, false, false);
  expect(screen.getByText("Unstaged")).toBeInTheDocument();
  expect(api.fileDiff).not.toHaveBeenCalled();
});

test("an untracked file is requested as untracked", async () => {
  vi.mocked(api.workingDiff).mockResolvedValue(wipDiff());
  wipView({ file: { ...wipFile, status: "Untracked" } });
  await screen.findByText("new one");
  expect(api.workingDiff).toHaveBeenCalledWith("/r", "src/a.ts", null, false, true, false, false);
});

test("Stage hunk runs a Patch for the whole hunk, then reloads", async () => {
  vi.mocked(api.workingDiff).mockResolvedValue(wipDiff());
  const run = vi.fn().mockResolvedValue(ok);
  wipView({ run });
  fireEvent.click(await screen.findByRole("button", { name: "Stage hunk" }));
  await waitFor(() => expect(run).toHaveBeenCalledWith(patch({ action: "Stage" })));
  await waitFor(() => expect(api.workingDiff).toHaveBeenCalledTimes(2));
});

test("selecting two lines relabels the hunk actions and sends their indices", async () => {
  vi.mocked(api.workingDiff).mockResolvedValue(wipDiff());
  const run = vi.fn().mockResolvedValue(ok);
  wipView({ run });
  await screen.findByText("new one");
  fireEvent.click(gutter("old one"));
  fireEvent.click(gutter("new two"), { shiftKey: true });
  // shift selects the changed lines 1..3
  fireEvent.click(await screen.findByRole("button", { name: "Stage 3 lines" }));
  await waitFor(() => expect(run).toHaveBeenCalledWith(patch({ action: "Stage", lines: [1, 2, 3] })));
});

test("two single clicks select two lines", async () => {
  vi.mocked(api.workingDiff).mockResolvedValue(wipDiff());
  const run = vi.fn().mockResolvedValue(ok);
  wipView({ run });
  await screen.findByText("new one");
  fireEvent.click(gutter("new one"));
  expect(screen.getByRole("button", { name: "Stage 1 line" })).toBeInTheDocument();
  fireEvent.click(gutter("new two"));
  fireEvent.click(screen.getByRole("button", { name: "Stage 2 lines" }));
  await waitFor(() => expect(run).toHaveBeenCalledWith(patch({ action: "Stage", lines: [2, 3] })));
});

test("a staged diff offers only Unstage", async () => {
  vi.mocked(api.workingDiff).mockResolvedValue(wipDiff());
  const run = vi.fn().mockResolvedValue(ok);
  wipView({ staged: true, run });
  const btn = await screen.findByRole("button", { name: "Unstage hunk" });
  expect(screen.getByText("Staged")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: /Stage hunk|Discard/ })).toBeNull();
  fireEvent.click(btn);
  await waitFor(() => expect(run).toHaveBeenCalledWith(patch({ action: "Unstage" })));
});

test("Discard confirms first and does nothing when declined", async () => {
  vi.mocked(api.workingDiff).mockResolvedValue(wipDiff());
  vi.mocked(confirmAction).mockResolvedValue(false);
  const run = vi.fn().mockResolvedValue(ok);
  wipView({ run });
  fireEvent.click(await screen.findByRole("button", { name: "Discard hunk…" }));
  await waitFor(() => expect(confirmAction).toHaveBeenCalledWith("Discard this hunk? This can't be undone.", "Discard"));
  expect(run).not.toHaveBeenCalled();
  expect(api.workingDiff).toHaveBeenCalledTimes(1);
});

test("Discard of selected lines confirms with the count, then runs", async () => {
  vi.mocked(api.workingDiff).mockResolvedValue(wipDiff());
  vi.mocked(confirmAction).mockResolvedValue(true);
  const run = vi.fn().mockResolvedValue(ok);
  wipView({ run });
  await screen.findByText("new one");
  fireEvent.click(gutter("new one"));
  fireEvent.click(gutter("new two"));
  fireEvent.click(screen.getByRole("button", { name: "Discard 2 lines…" }));
  await waitFor(() => expect(run).toHaveBeenCalledWith(patch({ action: "Discard", lines: [2, 3] })));
  expect(confirmAction).toHaveBeenCalledWith("Discard 2 selected lines? This can't be undone.", "Discard");
});

test("hash null disables hunk actions and line selection, with the reason", async () => {
  vi.mocked(api.workingDiff).mockResolvedValue(wipDiff({ hash: null }));
  wipView();
  const btn = await screen.findByRole("button", { name: "Stage hunk" });
  expect(btn).toBeDisabled();
  expect(btn).toHaveAttribute("title", "Hunk staging isn't available for this file");
  expect(screen.getByRole("button", { name: "Discard hunk…" })).toBeDisabled();
  fireEvent.click(gutter("new one"));
  expect(screen.getByRole("button", { name: "Stage hunk" })).toBeInTheDocument();
});

test("hash null with Ignore whitespace on says to turn it off", async () => {
  localStorage.setItem("gitlane.diff.ignoreWhitespace", "1");
  vi.mocked(api.workingDiff).mockResolvedValue(wipDiff({ hash: null }));
  wipView();
  expect(await screen.findByRole("button", { name: "Stage hunk" })).toHaveAttribute(
    "title",
    "Turn off Ignore whitespace to stage hunks or lines",
  );
});

test("a hunk with a no-newline line ignores gutter clicks but still stages whole", async () => {
  const d = wipDiff();
  d.hunks[0].lines[2].no_eol = true;
  vi.mocked(api.workingDiff).mockResolvedValue(d);
  wipView();
  await screen.findByText("new one");
  fireEvent.click(gutter("new two"));
  expect(screen.getByRole("button", { name: "Stage hunk" })).toBeEnabled();
  expect(gutter("new two")).toHaveAttribute("title", "This hunk changes the end of the file; stage the whole hunk");
});

test("line_select_on_added_and_deleted_files: their lines can be picked and staged", async () => {
  for (const status of ["Added", "Untracked", "Deleted"] as const) {
    vi.mocked(api.workingDiff).mockResolvedValue(wipDiff());
    const run = vi.fn().mockResolvedValue(ok);
    wipView({ file: { ...wipFile, status }, run });
    await screen.findByText("new one");
    expect(gutter("new one")).toHaveClass("pick");
    expect(gutter("new one")).not.toHaveAttribute("title");
    fireEvent.click(gutter("new one"));
    fireEvent.click(screen.getByRole("button", { name: "Stage 1 line" }));
    await waitFor(() => expect(run).toHaveBeenCalledWith(patch({ action: "Stage", lines: [2] })));
    cleanup();
  }
});

test("an untracked file with a hash offers hunk and line staging", async () => {
  vi.mocked(api.workingDiff).mockResolvedValue(wipDiff({ hash: "h1" }));
  const run = vi.fn().mockResolvedValue(ok);
  wipView({ file: { ...wipFile, status: "Untracked" }, run });
  await screen.findByText("new one");
  expect(screen.getByRole("button", { name: "Stage hunk" })).toBeEnabled();
  expect(screen.getByRole("button", { name: "Stage hunk" })).not.toHaveAttribute("title");
  expect(screen.queryByText("Hunk staging isn't available for this file")).toBeNull();
  fireEvent.click(gutter("new one"));
  fireEvent.click(gutter("new two"));
  fireEvent.click(screen.getByRole("button", { name: "Stage 2 lines" }));
  await waitFor(() => expect(run).toHaveBeenCalledWith(patch({ action: "Stage", lines: [2, 3] })));
});

test("failed_action_reloads_diff: a failed op still reloads and clears the selection", async () => {
  vi.mocked(api.workingDiff).mockResolvedValue(wipDiff());
  const run = vi.fn().mockResolvedValue({ ok: false, error: "stale", cancelled: false });
  wipView({ run });
  await screen.findByText("new one");
  fireEvent.click(gutter("new one"));
  fireEvent.click(screen.getByRole("button", { name: "Stage 1 line" }));
  await waitFor(() => expect(api.workingDiff).toHaveBeenCalledTimes(2));
  expect(await screen.findByRole("button", { name: "Stage hunk" })).toBeInTheDocument();
});

test("a changed reloadKey refetches without blanking the diff; a changed hash drops the selection", async () => {
  vi.mocked(api.workingDiff).mockResolvedValueOnce(wipDiff()).mockResolvedValueOnce(wipDiff({ hash: "h2" }));
  const { again } = wipView();
  await screen.findByText("new one");
  fireEvent.click(gutter("new one"));
  expect(screen.getByRole("button", { name: "Stage 1 line" })).toBeInTheDocument();
  again(1);
  expect(screen.getByText("new one")).toBeInTheDocument(); // still shown while reloading
  await waitFor(() => expect(api.workingDiff).toHaveBeenCalledTimes(2));
  expect(await screen.findByRole("button", { name: "Stage hunk" })).toBeInTheDocument();
});

test("with no hunks left it says No changes", async () => {
  vi.mocked(api.workingDiff).mockResolvedValueOnce(wipDiff()).mockResolvedValueOnce(wipDiff({ hunks: [] }));
  wipView();
  fireEvent.click(await screen.findByRole("button", { name: "Stage hunk" }));
  expect(await screen.findByText("No changes")).toBeInTheDocument();
});

test("commit diffs have no hunk actions", async () => {
  vi.mocked(api.fileDiff).mockResolvedValue(diff());
  view();
  await screen.findByText("new line");
  expect(screen.queryByRole("button", { name: /Stage|Discard/ })).toBeNull();
});

test("split mode sizes its columns by the longest line so long lines scroll instead of clipping", async () => {
  const d = wipDiff();
  d.hunks[0].lines[2].text = "x".repeat(300);
  vi.mocked(api.workingDiff).mockResolvedValue(d);
  const { container } = wipView();
  await screen.findByText("new two");
  fireEvent.click(screen.getByRole("button", { name: "Split" }));
  const spacer = container.querySelector(".diff-spacer") as HTMLElement;
  expect(spacer.style.getPropertyValue("--split-col")).toBe(`${48 + 14 + 300 + 2}ch`);
  // Cells must not clip: the row is as wide as its content, the pane scrolls.
  expect(container.querySelector(".diff-row.split")).not.toBeNull();
});

test("initialForce requests the diff with force and reports each load", async () => {
  vi.mocked(api.fileDiff).mockResolvedValue(diff());
  const onLoaded = vi.fn();
  render(
    <DiffView
      root="/r"
      source={{ kind: "commit", sha: "a".repeat(40), parent: null, file }}
      onClose={vi.fn()}
      initialForce
      onLoaded={onLoaded}
    />,
  );
  expect(await screen.findByText("new line")).toBeInTheDocument();
  expect(api.fileDiff).toHaveBeenCalledTimes(1);
  expect(api.fileDiff).toHaveBeenLastCalledWith("/r", "a".repeat(40), null, "src/a.ts", null, false, true);
  expect(onLoaded).toHaveBeenCalledTimes(1);
});

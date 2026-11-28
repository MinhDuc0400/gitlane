// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { DiffLine, FileChange, FileDiff, WipFile, WorkingDiff } from "../types";

vi.mock("../api", () => ({ fileDiff: vi.fn(), workingDiff: vi.fn() }));
vi.mock("../dialogs/confirm", () => ({ confirmAction: vi.fn() }));
import * as api from "../api";
import { confirmAction } from "../dialogs/confirm";
import type { OpOutcome } from "../ops/useOps";
import { readFileSync } from "node:fs";
import { DiffView, SPLIT_CHROME_PX, type DiffSource } from "./DiffView";
import { splitRowHeight } from "./split";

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

// ---- split wrapping ----

// A stubbed layout: the pane is 800 px wide and a character is 7 px, so each split half holds
// floor((400 - 56 gutter (48 + 8 padding) - 1 border - 14 sign) / 7) = 47 characters of code.
const PANE_PX = 800;
const CHAR_PX = 7;
const COLS = 47;
function stubLayout(width = { px: PANE_PX }) {
  const saved = (["clientWidth", "scrollWidth"] as const).map((k) => [k, Object.getOwnPropertyDescriptor(HTMLElement.prototype, k)] as const);
  const rect = Element.prototype.getBoundingClientRect;
  Object.defineProperty(HTMLElement.prototype, "clientWidth", {
    configurable: true,
    get() {
      const el = this as HTMLElement;
      return el.classList.contains("diff-scroll") || el.classList.contains("diff-row") ? width.px : 0;
    },
  });
  // A row needs no sideways scroll when its code wraps; unwrapped code is as wide as its text.
  Object.defineProperty(HTMLElement.prototype, "scrollWidth", {
    configurable: true,
    get() {
      const el = this as HTMLElement;
      const texts = [...el.querySelectorAll(".diff-text")];
      if (texts.every((t) => t.classList.contains("wrap"))) return width.px;
      return Math.max(width.px, ...texts.map((t) => 48 + (t.textContent ?? "").length * CHAR_PX));
    },
  });
  Element.prototype.getBoundingClientRect = function () {
    const w = (this as HTMLElement).classList.contains("diff-charprobe") ? (this.textContent ?? "").length * CHAR_PX : 0;
    return { width: w, height: 0, top: 0, left: 0, right: w, bottom: 0, x: 0, y: 0, toJSON: () => ({}) } as DOMRect;
  };
  return () => {
    for (const [k, d] of saved) if (d) Object.defineProperty(HTMLElement.prototype, k, d);
    else delete (HTMLElement.prototype as unknown as Record<string, unknown>)[k];
    Element.prototype.getBoundingClientRect = rect;
  };
}
let unstub: (() => void) | null = null;
afterEach(() => {
  unstub?.();
  unstub = null;
  vi.unstubAllGlobals();
});
const rowOf = (text: string) => screen.getAllByText(text)[0].closest(".diff-row") as HTMLElement;

test("split_wraps_long_lines: long code wraps inside its half, so the row needs no sideways scroll", async () => {
  unstub = stubLayout();
  const d = wipDiff();
  d.hunks[0].lines[2].text = "x".repeat(300);
  vi.mocked(api.workingDiff).mockResolvedValue(d);
  const { container } = wipView();
  await screen.findByText("new two");
  fireEvent.click(screen.getByRole("button", { name: "Split" }));
  const row = rowOf("x".repeat(300));
  expect(row.querySelector(".diff-cell.right .diff-text")).toHaveClass("wrap");
  expect(row.scrollWidth).toBeLessThanOrEqual(row.clientWidth);
  // No longest-line sizing any more: each side is half the pane.
  const spacer = container.querySelector(".diff-spacer") as HTMLElement;
  expect(spacer.style.getPropertyValue("--split-col")).toBe("");
  // 300 characters in 47-character lines is 7 lines tall; the next row starts below it.
  expect(row.style.height).toBe(`${7 * 18}px`);
  expect(rowOf("new two").style.top).toBe(`${2 * 18 + 7 * 18}px`);
  expect(spacer.style.height).toBe(`${3 * 18 + 7 * 18}px`);
});

test("split_row_height_follows_wrapped_lines: two wrapped lines are twice one line", () => {
  const line = (text: string): DiffLine => ({ kind: "Add", old_no: null, new_no: 1, text, no_eol: false });
  const one = splitRowHeight({ left: null, right: line("x".repeat(COLS)) }, COLS, 18);
  const two = splitRowHeight({ left: null, right: line("x".repeat(COLS + 1)) }, COLS, 18);
  expect(one).toBe(18);
  expect(two).toBe(2 * one);
  // The taller side sets the height; tabs count to the next multiple of 8; hunk bars never wrap.
  expect(splitRowHeight({ left: line("x".repeat(3 * COLS)), right: line("y") }, COLS, 18)).toBe(3 * 18);
  expect(splitRowHeight({ left: line("\t".repeat(5)), right: null }, COLS, 18)).toBe(18);
  expect(splitRowHeight({ kind: "hunk", header: "@".repeat(500), hunk: 0 }, COLS, 18)).toBe(18);
  // An unknown width (no layout yet) never wraps.
  expect(splitRowHeight({ left: null, right: line("x".repeat(500)) }, 0, 18)).toBe(18);
});

test("split_fits_exactly_cols: at the real gutter width, cols characters are one line and cols + 1 are two", async () => {
  unstub = stubLayout();
  const d = wipDiff();
  d.hunks[0].lines[1].text = "a".repeat(COLS);
  d.hunks[0].lines[2].text = "b".repeat(COLS);
  d.hunks[0].lines[3].text = "c".repeat(COLS + 1);
  vi.mocked(api.workingDiff).mockResolvedValue(d);
  wipView();
  await screen.findByText("c".repeat(COLS + 1));
  fireEvent.click(screen.getByRole("button", { name: "Split" }));
  expect(rowOf("b".repeat(COLS)).style.height).toBe("18px");
  expect(rowOf("c".repeat(COLS + 1)).style.height).toBe(`${2 * 18}px`);
});

test("split_wide_characters_count_two_columns", () => {
  const line = (text: string): DiffLine => ({ kind: "Add", old_no: null, new_no: 1, text, no_eol: false });
  const row = (text: string) => ({ left: null, right: line(text) });
  // 30 ASCII characters fit a 30-column line; 30 wide ones need 60 columns.
  expect(splitRowHeight(row("a".repeat(30)), 30, 18)).toBe(18);
  expect(splitRowHeight(row("漢".repeat(30)), 30, 18)).toBe(2 * 18);
  expect(splitRowHeight(row("한".repeat(30)), 30, 18)).toBe(2 * 18);
  expect(splitRowHeight(row("Ａ".repeat(30)), 30, 18)).toBe(2 * 18);
  expect(splitRowHeight(row("🎉".repeat(30)), 30, 18)).toBe(2 * 18);
  expect(splitRowHeight(row("☀".repeat(30)), 30, 18)).toBe(2 * 18);
  // Emoji outside the main emoji blocks: ⭐ ⬛ ⭕ ⌛ ⏩ 🀄 🃏 🈁 🆎.
  for (const ch of ["⭐", "⬛", "⭕", "⌛", "⏩", "🀄", "🃏", "🈁", "🆎"]) expect(splitRowHeight(row(ch.repeat(30)), 30, 18)).toBe(2 * 18);
  // Devanagari falls back to a font about 9.2 px wide against 7.2 px: count it as two columns.
  expect(splitRowHeight(row("क".repeat(30)), 30, 18)).toBe(2 * 18);
  // Combining marks and zero-width joiners keep their one column (an over-count, never a clip).
  expect(splitRowHeight(row("e\u0301".repeat(15)), 30, 18)).toBe(18);
});

test("split_tab_on_a_wrapped_line_adds_a_line", () => {
  const line = (text: string): DiffLine => ({ kind: "Add", old_no: null, new_no: 1, text, no_eol: false });
  const row = (text: string) => ({ left: null, right: line(text) });
  // Tab stops restart on each visual line, so one tab after a wrap can take up to 8 columns.
  expect(splitRowHeight(row("x".repeat(COLS + 1)), COLS, 18)).toBe(2 * 18);
  expect(splitRowHeight(row("x".repeat(COLS) + "\t"), COLS, 18)).toBe(3 * 18);
  // A tab on a line that does not wrap changes nothing.
  expect(splitRowHeight(row("\tx"), COLS, 18)).toBe(18);
});

// The chrome constant mirrors App.css by hand; this ties it to the CSS text. (Read from disk:
// Vitest empties `?raw` CSS imports.)
test("split_chrome_matches_css: SPLIT_CHROME_PX is .diff-no width + padding-right + divider + .diff-sign width", () => {
  const css = readFileSync(`${process.cwd()}/src/App.css`, "utf8");
  const rule = (selector: string) => {
    const m = new RegExp(`^${selector.replace(/\./g, "\\.")} \\{([^}]*)\\}`, "m").exec(css);
    expect(m, selector).not.toBeNull();
    return m![1];
  };
  const px = (body: string, prop: string) => {
    const m = new RegExp(`(?:^|[;\\s])${prop}:\\s*(\\d+)px`).exec(body);
    expect(m, prop).not.toBeNull();
    return Number(m![1]);
  };
  const no = rule(".diff-no");
  const sum = px(no, "width") + px(no, "padding-right") + px(rule(".diff-cell.right"), "border-left") + px(rule(".diff-sign"), "width");
  expect(sum).toBe(SPLIT_CHROME_PX);
});

test("unified_unchanged: unified rows keep their fixed height with long lines", async () => {
  unstub = stubLayout();
  const d = wipDiff();
  d.hunks[0].lines[2].text = "x".repeat(300);
  vi.mocked(api.workingDiff).mockResolvedValue(d);
  const { container } = wipView();
  await screen.findByText("new two");
  const row = rowOf("x".repeat(300));
  expect(row.style.height).toBe("18px");
  expect(row.querySelector(".diff-text")).not.toHaveClass("wrap");
  expect(rowOf("new two").style.top).toBe(`${4 * 18}px`);
  expect((container.querySelector(".diff-spacer") as HTMLElement).style.height).toBe(`${5 * 18}px`);
});

test("split keeps the top row in place when a width change re-wraps the rows above it", async () => {
  const observers: (() => void)[] = [];
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(private cb: () => void) {
        observers.push(() => this.cb());
      }
      observe() {}
      disconnect() {}
    },
  );
  const width = { px: PANE_PX };
  unstub = stubLayout(width);
  const d = wipDiff();
  d.hunks[0].lines = Array.from({ length: 60 }, (_, i) => ({ kind: "Context" as const, old_no: i + 1, new_no: i + 1, text: `${i}:` + "x".repeat(60), no_eol: false }));
  vi.mocked(api.workingDiff).mockResolvedValue(d);
  const { container } = wipView();
  await screen.findAllByText(/^0:/);
  fireEvent.click(screen.getByRole("button", { name: "Split" }));
  const el = container.querySelector(".diff-scroll") as HTMLElement;
  // 62 characters in 47-character lines: two lines a row. Put row 21 (line 20) at the top, 5 px in.
  expect(rowOf("20:" + "x".repeat(60)).style.top).toBe(`${18 + 20 * 36}px`);
  el.scrollTop = 18 + 20 * 36 + 5;
  fireEvent.scroll(el);
  // Twice as wide: every row is one line again.
  width.px = 2 * PANE_PX;
  act(() => observers.forEach((o) => o()));
  await waitFor(() => expect(rowOf("20:" + "x".repeat(60)).style.top).toBe(`${18 + 20 * 18}px`));
  expect(el.scrollTop).toBe(18 + 20 * 18 + 5);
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

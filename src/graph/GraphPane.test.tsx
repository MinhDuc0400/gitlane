// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { MenuEntry } from "../menu";
import type { GraphFilter, GraphRow, GraphSummary } from "../types";
import { fakePage, fakeRow } from "./testRows";

vi.mock("../api", () => ({
  graphOpen: vi.fn(),
  graphRows: vi.fn(),
  graphFind: vi.fn(),
  graphSetFilter: vi.fn(),
  graphRowOf: vi.fn(),
  reportPerf: vi.fn(),
}));
vi.mock("../menu", () => ({ showContextMenu: vi.fn() }));
vi.mock("@tauri-apps/plugin-clipboard-manager", () => ({ writeText: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));

import * as api from "../api";
import { showContextMenu } from "../menu";
import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import { listen } from "@tauri-apps/api/event";
import { GraphPane } from "./GraphPane";

const ROOT = "/repo";
const VIEWPORT = 480; // 20 rows
const noFilter: GraphFilter = { solo: [], hidden: [] };
const summary = (len: number, filter = noFilter, generation = 1): GraphSummary => ({
  generation,
  len,
  width: 3,
  filter,
});

const clientHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientHeight");
const getContext = HTMLCanvasElement.prototype.getContext;

beforeEach(() => {
  vi.resetAllMocks();
  Object.defineProperty(HTMLElement.prototype, "clientHeight", {
    configurable: true,
    get() {
      return (this as HTMLElement).classList.contains("graph-scroll") ? VIEWPORT : 0;
    },
  });
  // Like a browser, a programmatic scroll fires a scroll event (synchronously here).
  Object.defineProperty(HTMLElement.prototype, "scrollTop", {
    configurable: true,
    get() {
      return (this as { _top?: number })._top ?? 0;
    },
    set(v: number) {
      (this as { _top?: number })._top = v;
      (this as HTMLElement).dispatchEvent(new Event("scroll"));
    },
  });
  // Any canvas method is a no-op spy; property writes are kept.
  HTMLCanvasElement.prototype.getContext = function () {
    const ctx: Record<string | symbol, unknown> = {};
    return new Proxy(ctx, {
      get: (t, p) => (p in t ? t[p] : (t[p] = vi.fn())),
      set: (t, p, v) => ((t[p] = v), true),
    });
  } as unknown as typeof getContext;
  vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => setTimeout(() => cb(performance.now()), 0));
  vi.stubGlobal("cancelAnimationFrame", (id: number) => clearTimeout(id));
  vi.mocked(api.reportPerf).mockResolvedValue(undefined);
  vi.mocked(writeText).mockResolvedValue(undefined);
  vi.mocked(showContextMenu).mockResolvedValue(undefined);
  for (const k of Object.keys(listeners)) delete listeners[k];
  vi.mocked(listen).mockImplementation(async (name, cb) => {
    listeners[name] = cb as (e: { payload: unknown }) => void;
    return () => {
      delete listeners[name];
    };
  });
});

const listeners: Record<string, (e: { payload: unknown }) => void> = {};

/** Delivers a backend `repo-changed` event once the pane has subscribed. */
async function repoChanged(payload: { root: string; generation: number; refs: boolean; worktree: boolean }) {
  await waitFor(() => expect(listeners["repo-changed"]).toBeDefined());
  await act(async () => listeners["repo-changed"]({ payload }));
}

/** Generation `generation` after `shift` new commits landed on top: old row i is now row i + shift. */
function shiftedPage(generation: number, start: number, count: number, len: number, shift: number) {
  const rows = [];
  for (let i = start; i < Math.min(start + count, len); i++) {
    rows.push(i < shift ? fakeRow(90_000 + i, { row: i }) : { ...fakeRow(i - shift), row: i });
  }
  return { generation, start, rows };
}

function deferred<T>() {
  let resolve!: (v: T) => void;
  const promise = new Promise<T>((r) => (resolve = r));
  return { promise, resolve };
}

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  if (clientHeight) Object.defineProperty(HTMLElement.prototype, "clientHeight", clientHeight);
  delete (HTMLElement.prototype as { scrollTop?: number }).scrollTop;
  HTMLCanvasElement.prototype.getContext = getContext;
});

function serve(len: number, filter = noFilter) {
  vi.mocked(api.graphOpen).mockResolvedValue(summary(len, filter));
  vi.mocked(api.graphRows).mockImplementation(async (_root, start, count) => fakePage(1, start, count, len));
}

type Jump = { sha: string; nonce: number } | null;

/** Holds the selection like App does, so ↑/↓ see the updated `selectedSha`. */
function Harness({ onSelect, jumpTo = null, onJumpMissing = () => {}, rowMenu }: {
  rowMenu?: (row: GraphRow) => MenuEntry[] | Promise<MenuEntry[]>;
  onSelect: (sha: string | null) => void;
  jumpTo?: Jump;
  onJumpMissing?: (sha: string) => void;
}) {
  const [selected, setSelected] = useState<string | null>(null);
  return (
    <GraphPane
      root={ROOT}
      selectedSha={selected}
      onSelect={(sha) => {
        setSelected(sha);
        onSelect(sha);
      }}
      jumpTo={jumpTo}
      onJumpMissing={onJumpMissing}
      rowMenu={rowMenu}
    />
  );
}

const option = (i: number) => screen.getByText(`commit ${i}`).closest("[role=option]") as HTMLElement;

test("renders_only_the_visible_window_of_100k_rows", async () => {
  serve(100_000);
  render(<Harness onSelect={() => {}} />);
  await screen.findByText("commit 0");
  const rows = screen.getAllByRole("option");
  expect(rows.length).toBeGreaterThan(0);
  expect(rows.length).toBeLessThan(100);
  expect(api.graphOpen).toHaveBeenCalledWith(ROOT);
  // Only the first page was needed; every request stays within the backend cap.
  expect(vi.mocked(api.graphRows).mock.calls).toEqual([[ROOT, 0, 200]]);
  expect(screen.getByRole("listbox").querySelector(".graph-spacer")).toHaveStyle({ height: "2400000px" });
});

test("click_selects_and_arrow_down_moves_the_selection", async () => {
  serve(1000);
  const onSelect = vi.fn();
  render(<Harness onSelect={onSelect} />);
  await screen.findByText("commit 2");
  fireEvent.click(option(2));
  expect(onSelect).toHaveBeenLastCalledWith(fakeRow(2).sha);
  expect(option(2)).toHaveAttribute("aria-selected", "true");

  fireEvent.keyDown(screen.getByRole("listbox"), { key: "ArrowDown" });
  expect(onSelect).toHaveBeenLastCalledWith(fakeRow(3).sha);
  expect(option(3)).toHaveAttribute("aria-selected", "true");
  fireEvent.keyDown(screen.getByRole("listbox"), { key: "ArrowUp" });
  fireEvent.keyDown(screen.getByRole("listbox"), { key: "ArrowUp" });
  expect(onSelect).toHaveBeenLastCalledWith(fakeRow(1).sha);
});

test("arrow_down_scrolls_the_selection_into_view", async () => {
  serve(1000);
  const onSelect = vi.fn();
  render(<Harness onSelect={onSelect} />);
  await screen.findByText("commit 19");
  fireEvent.click(option(19)); // last fully visible row
  fireEvent.keyDown(screen.getByRole("listbox"), { key: "ArrowDown" });
  expect(onSelect).toHaveBeenLastCalledWith(fakeRow(20).sha);
  const el = screen.getByRole("listbox");
  expect(el.scrollTop).toBe(21 * 24 - VIEWPORT);
});

test("find_shows_k_of_n_and_enter_selects_the_next_match", async () => {
  serve(10_000);
  vi.mocked(api.graphFind).mockResolvedValue({ generation: 1, rows: [3, 40, 7000] });
  const onSelect = vi.fn();
  render(<Harness onSelect={onSelect} />);
  await screen.findByText("commit 0");

  fireEvent.keyDown(window, { key: "f", metaKey: true });
  const input = screen.getByRole("searchbox", { name: "Find commits" });
  expect(input).toHaveFocus();
  fireEvent.change(input, { target: { value: "f" } });
  fireEvent.change(input, { target: { value: "fi" } });
  fireEvent.change(input, { target: { value: "fix" } });
  expect(await screen.findByText("1 of 3")).toBeInTheDocument();
  expect(api.graphFind).toHaveBeenCalledTimes(1);
  expect(api.graphFind).toHaveBeenCalledWith(ROOT, "fix");
  expect(onSelect).toHaveBeenLastCalledWith(fakeRow(3).sha);
  expect(option(3)).toHaveClass("match");
  expect(option(4)).not.toHaveClass("match");

  fireEvent.keyDown(input, { key: "Enter" });
  expect(screen.getByText("2 of 3")).toBeInTheDocument();
  expect(onSelect).toHaveBeenLastCalledWith(fakeRow(40).sha);
  expect(option(40)).toHaveAttribute("aria-selected", "true");

  // ⇧Enter wraps backwards from the first match to the last (row 7000, not loaded yet).
  fireEvent.keyDown(input, { key: "Enter", shiftKey: true });
  fireEvent.keyDown(input, { key: "Enter", shiftKey: true });
  expect(screen.getByText("3 of 3")).toBeInTheDocument();
  await waitFor(() => expect(onSelect).toHaveBeenLastCalledWith(fakeRow(7000).sha));
  const el = screen.getByRole("listbox");
  expect(7000 * 24).toBeGreaterThanOrEqual(el.scrollTop);
  expect(7000 * 24 + 24).toBeLessThanOrEqual(el.scrollTop + VIEWPORT);

  fireEvent.keyDown(input, { key: "Escape" });
  expect(screen.queryByRole("searchbox")).toBeNull();
});

test("find_reruns_after_refresh", async () => {
  serve(100);
  vi.mocked(api.graphFind).mockResolvedValueOnce({ generation: 1, rows: [3, 40, 70] });
  render(<Harness onSelect={() => {}} />);
  await screen.findByText("commit 0");
  fireEvent.keyDown(window, { key: "f", metaKey: true });
  fireEvent.change(screen.getByRole("searchbox", { name: "Find commits" }), { target: { value: "fix" } });
  expect(await screen.findByText("1 of 3")).toBeInTheDocument();

  vi.mocked(api.graphOpen).mockResolvedValue(summary(101, noFilter, 2));
  vi.mocked(api.graphRows).mockImplementation(async (_r, start, count) => shiftedPage(2, start, count, 101, 1));
  vi.mocked(api.graphRowOf).mockResolvedValue(null);
  vi.mocked(api.graphFind).mockResolvedValueOnce({ generation: 2, rows: [4, 41] });
  await repoChanged({ root: ROOT, generation: 2, refs: true, worktree: false });

  await waitFor(() => expect(api.graphFind).toHaveBeenCalledTimes(2));
  expect(api.graphFind).toHaveBeenLastCalledWith(ROOT, "fix");
  expect(await screen.findByText("1 of 2")).toBeInTheDocument();
});

test("find_without_matches_says_so", async () => {
  serve(100);
  vi.mocked(api.graphFind).mockResolvedValue({ generation: 1, rows: [] });
  render(<Harness onSelect={() => {}} />);
  await screen.findByText("commit 0");
  fireEvent.keyDown(window, { key: "f", metaKey: true });
  fireEvent.change(screen.getByRole("searchbox"), { target: { value: "zzz" } });
  expect(await screen.findByText("No matches")).toBeInTheDocument();
});

test("empty_filter_view_offers_clear", async () => {
  const filter = { solo: ["refs/heads/gone"], hidden: [] };
  vi.mocked(api.graphOpen).mockResolvedValue(summary(0, filter));
  vi.mocked(api.graphSetFilter).mockResolvedValue(summary(5));
  vi.mocked(api.graphRows).mockImplementation(async (_r, start, count) => fakePage(1, start, count, 5));
  render(<Harness onSelect={() => {}} />);
  expect(await screen.findByText("No commits match the current filter")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Clear" }));
  expect(api.graphSetFilter).toHaveBeenCalledWith(ROOT, { solo: [], hidden: [] });
  expect(await screen.findByText("commit 4")).toBeInTheDocument();
  expect(screen.queryByText("No commits match the current filter")).toBeNull();
  expect(api.graphRows).not.toHaveBeenCalledWith(ROOT, expect.anything(), 0);
});

test("empty_repo_says_no_commits_yet", async () => {
  serve(0);
  render(<Harness onSelect={() => {}} />);
  expect(await screen.findByText("No commits yet")).toBeInTheDocument();
  expect(api.graphRows).not.toHaveBeenCalled();
});

test("filter_chip_names_the_filter", async () => {
  serve(10, { solo: ["refs/heads/feature", "refs/remotes/origin/main"], hidden: [] });
  const { unmount } = render(<Harness onSelect={() => {}} />);
  const chip = await screen.findByRole("status", { name: "Graph filter" });
  expect(chip).toHaveTextContent("Solo: feature, origin/main");
  expect(within(chip).getByRole("button", { name: "Clear" })).toBeInTheDocument();
  unmount();

  serve(10, { solo: [], hidden: ["refs/heads/a", "refs/tags/b"] });
  render(<Harness onSelect={() => {}} />);
  expect(await screen.findByRole("status", { name: "Graph filter" })).toHaveTextContent("Hidden: 2");
});

test("stale_generation_page_is_dropped_and_requested_again", async () => {
  serve(50);
  vi.mocked(api.graphRows)
    .mockResolvedValueOnce(fakePage(0, 0, 200, 50))
    .mockImplementation(async (_r, start, count) => fakePage(1, start, count, 50));
  render(<Harness onSelect={() => {}} />);
  expect(await screen.findByText("commit 0")).toBeInTheDocument();
  expect(vi.mocked(api.graphRows).mock.calls).toEqual([
    [ROOT, 0, 200],
    [ROOT, 0, 200],
  ]);
});

test("newer_generation_page_reloads_the_summary", async () => {
  vi.mocked(api.graphOpen).mockResolvedValueOnce(summary(50, noFilter, 1)).mockResolvedValue(summary(60, noFilter, 2));
  vi.mocked(api.graphRows).mockImplementation(async (_r, start, count) => fakePage(2, start, count, 60));
  render(<Harness onSelect={() => {}} />);
  expect(await screen.findByText("commit 0")).toBeInTheDocument();
  expect(api.graphOpen).toHaveBeenCalledTimes(2);
  expect(screen.getByRole("listbox").querySelector(".graph-spacer")).toHaveStyle({ height: `${60 * 24}px` });
});

test("first_paint_is_reported_once", async () => {
  serve(10_000);
  render(<Harness onSelect={() => {}} />);
  await screen.findByText("commit 0");
  await waitFor(() => expect(api.reportPerf).toHaveBeenCalledWith("first_paint", expect.any(Number)));
  const el = screen.getByRole("listbox");
  act(() => {
    el.scrollTop = 5000 * 24;
  });
  await screen.findByText("commit 5000");
  await act(async () => new Promise((r) => setTimeout(r, 10)));
  expect(api.reportPerf).toHaveBeenCalledTimes(1);
});

test("right_click_offers_copy_commit_sha", async () => {
  serve(10);
  render(<Harness onSelect={() => {}} />);
  await screen.findByText("commit 1");
  fireEvent.contextMenu(option(1));
  await waitFor(() => expect(showContextMenu).toHaveBeenCalledTimes(1));
  const items = vi.mocked(showContextMenu).mock.calls[0][0];
  expect(items.map((i) => i.label)).toEqual(["Copy commit SHA"]);
  items[0].action!();
  expect(writeText).toHaveBeenCalledWith(fakeRow(1).sha);
});

test("rowMenu_is_used_on_right_click", async () => {
  serve(10);
  const rowMenu = vi.fn((row: GraphRow): MenuEntry[] => [{ label: `menu for ${row.summary}`, action: () => {} }]);
  render(<Harness onSelect={() => {}} rowMenu={rowMenu} />);
  await screen.findByText("commit 1");
  fireEvent.contextMenu(option(1));
  expect(rowMenu).toHaveBeenCalledWith(expect.objectContaining({ sha: fakeRow(1).sha }));
  await waitFor(() => expect(showContextMenu).toHaveBeenCalled());
  expect(vi.mocked(showContextMenu).mock.calls[0][0].map((i) => i.label)).toEqual(["menu for commit 1"]);
});

test("rowMenu_may_return_a_promise", async () => {
  serve(10);
  const rowMenu = vi.fn(async (row: GraphRow): Promise<MenuEntry[]> => [{ label: `late ${row.summary}`, action: () => {} }]);
  render(<Harness onSelect={() => {}} rowMenu={rowMenu} />);
  await screen.findByText("commit 1");
  fireEvent.contextMenu(option(1));
  await waitFor(() => expect(showContextMenu).toHaveBeenCalled());
  expect(vi.mocked(showContextMenu).mock.calls[0][0].map((i) => i.label)).toEqual(["late commit 1"]);
});

test("jump_to_scrolls_and_selects", async () => {
  serve(10_000);
  vi.mocked(api.graphRowOf).mockResolvedValue(500);
  const onSelect = vi.fn();
  const { rerender } = render(<Harness onSelect={onSelect} />);
  await screen.findByText("commit 0");
  const sha = fakeRow(500).sha;
  rerender(<Harness onSelect={onSelect} jumpTo={{ sha, nonce: 1 }} />);
  await waitFor(() => expect(onSelect).toHaveBeenCalledWith(sha));
  expect(api.graphRowOf).toHaveBeenCalledWith(ROOT, sha);
  const el = screen.getByRole("listbox");
  expect(500 * 24).toBeGreaterThanOrEqual(el.scrollTop);
  expect(500 * 24 + 24).toBeLessThanOrEqual(el.scrollTop + VIEWPORT);
  expect(await screen.findByText("commit 500")).toBeInTheDocument();
  expect(option(500)).toHaveAttribute("aria-selected", "true");
});

test("jump_to_the_already_selected_commit_scrolls_back_without_snapping_later", async () => {
  serve(10_000);
  vi.mocked(api.graphRowOf).mockResolvedValue(2);
  const onSelect = vi.fn();
  const { rerender } = render(<Harness onSelect={onSelect} />);
  await screen.findByText("commit 2");
  fireEvent.click(option(2));
  const el = screen.getByRole("listbox");
  act(() => {
    el.scrollTop = 5000 * 24; // selected row far out of view
  });
  await screen.findByText("commit 5000");

  const sha = fakeRow(2).sha;
  rerender(<Harness onSelect={onSelect} jumpTo={{ sha, nonce: 1 }} />);
  await waitFor(() => expect(el.scrollTop).toBeLessThanOrEqual(2 * 24));
  expect(2 * 24 + 24).toBeLessThanOrEqual(el.scrollTop + VIEWPORT);

  // A later scroll (window change → re-render) must not be yanked back to the row.
  act(() => {
    el.scrollTop = 3000 * 24;
  });
  await screen.findByText("commit 3000");
  expect(el.scrollTop).toBe(3000 * 24);
});

test("reselecting_the_selected_row_does_not_snap_back_on_the_next_scroll", async () => {
  serve(10_000);
  const onSelect = vi.fn();
  render(<Harness onSelect={onSelect} />);
  await screen.findByText("commit 0");
  fireEvent.click(option(0));
  fireEvent.click(option(0)); // same row again: every setter bails out
  const el = screen.getByRole("listbox");
  act(() => {
    el.scrollTop = 24 * 40;
  });
  await screen.findByText("commit 50");
  expect(el.scrollTop).toBe(24 * 40);
});

test("jump_to_missing_calls_onJumpMissing", async () => {
  serve(100);
  vi.mocked(api.graphRowOf).mockResolvedValue(null);
  const onSelect = vi.fn();
  const onJumpMissing = vi.fn();
  const { rerender } = render(<Harness onSelect={onSelect} onJumpMissing={onJumpMissing} />);
  await screen.findByText("commit 0");
  rerender(<Harness onSelect={onSelect} onJumpMissing={onJumpMissing} jumpTo={{ sha: "abc1234", nonce: 1 }} />);
  await waitFor(() => expect(onJumpMissing).toHaveBeenCalledWith("abc1234"));
  expect(onSelect).not.toHaveBeenCalled();
});

test("graph_open_error_is_shown_verbatim", async () => {
  vi.mocked(api.graphOpen).mockRejectedValue("fatal: bad object HEAD");
  render(<Harness onSelect={() => {}} />);
  expect(await screen.findByRole("alert")).toHaveTextContent("fatal: bad object HEAD");
});

test("a pushed summary replaces the view and reports the new filter", async () => {
  serve(1000);
  const onFilterChange = vi.fn();
  const view = render(<GraphPane root={ROOT} selectedSha={null} onSelect={() => {}} jumpTo={null} onJumpMissing={() => {}} onFilterChange={onFilterChange} />);
  await screen.findByText("commit 0");
  expect(onFilterChange).toHaveBeenLastCalledWith(noFilter);

  const filter = { solo: ["refs/heads/main"], hidden: [] };
  vi.mocked(api.graphRows).mockImplementation(async (_root, start, count) => fakePage(2, start, count, 5));
  const pushed = { root: ROOT, summary: summary(5, filter, 2) };
  view.rerender(<GraphPane root={ROOT} selectedSha={null} onSelect={() => {}} jumpTo={null} onJumpMissing={() => {}} onFilterChange={onFilterChange} pushed={pushed} />);
  expect(await screen.findByLabelText("Graph filter")).toHaveTextContent("Solo: main");
  expect(onFilterChange).toHaveBeenLastCalledWith(filter);
  await waitFor(() => expect(screen.getByRole("listbox").querySelector(".graph-spacer")).toHaveStyle({ height: "120px" }));

  // A summary pushed for another repo is ignored.
  view.rerender(<GraphPane root={ROOT} selectedSha={null} onSelect={() => {}} jumpTo={null} onJumpMissing={() => {}} onFilterChange={onFilterChange} pushed={{ root: "/other", summary: summary(9, noFilter, 3) }} />);
  expect(screen.getByRole("listbox").querySelector(".graph-spacer")).toHaveStyle({ height: "120px" });
});

test("repo_changed_keeps_the_scroll_anchor_and_the_selection", async () => {
  serve(1000);
  const onSelect = vi.fn();
  render(<Harness onSelect={onSelect} />);
  await screen.findByText("commit 3");
  fireEvent.click(option(3));
  const el = screen.getByRole("listbox");
  act(() => {
    el.scrollTop = 10 * 24 + 5; // top visible row: commit 10, 5 px into it
  });
  await screen.findByText("commit 25");

  const x = fakeRow(10).sha;
  vi.mocked(api.graphOpen).mockResolvedValue(summary(1002, noFilter, 2));
  vi.mocked(api.graphRows).mockImplementation(async (_r, start, count) => shiftedPage(2, start, count, 1002, 2));
  vi.mocked(api.graphRowOf).mockImplementation(async (_r, sha) => (sha === x ? 12 : sha === fakeRow(3).sha ? 5 : null));
  await repoChanged({ root: ROOT, generation: 2, refs: true, worktree: false });

  await waitFor(() => expect(el.scrollTop).toBe(12 * 24 + 5));
  expect(api.graphRowOf).toHaveBeenCalledWith(ROOT, x);
  expect(screen.getByRole("listbox").querySelector(".graph-spacer")).toHaveStyle({ height: `${1002 * 24}px` });
  // Rows come from the new generation, and the selection follows its commit to row 5.
  await waitFor(() => expect(option(3)).toHaveAttribute("aria-selected", "true"));
  expect(option(3)).toHaveStyle({ top: `${5 * 24}px` });
  expect(screen.getByText("commit 10").closest("[role=option]")).toHaveStyle({ top: `${12 * 24}px` });
  expect(onSelect).toHaveBeenLastCalledWith(fakeRow(3).sha);
  expect(onSelect).not.toHaveBeenCalledWith(null);
});

test("repo_changed_at_the_very_top_stays_at_the_top_so_new_commits_show", async () => {
  serve(1000);
  render(<Harness onSelect={() => {}} />);
  await screen.findByText("commit 0");
  const el = screen.getByRole("listbox");
  expect(el.scrollTop).toBe(0);
  vi.mocked(api.graphOpen).mockResolvedValue(summary(1001, noFilter, 2));
  vi.mocked(api.graphRows).mockImplementation(async (_r, start, count) => shiftedPage(2, start, count, 1001, 1));
  vi.mocked(api.graphRowOf).mockImplementation(async (_r, sha) => (sha === fakeRow(0).sha ? 1 : null));
  await repoChanged({ root: ROOT, generation: 2, refs: true, worktree: false });
  await waitFor(() => expect(screen.getByRole("listbox").querySelector(".graph-spacer")).toHaveStyle({ height: `${1001 * 24}px` }));
  // The new commit is row 0, on screen; the old top commit simply moved down.
  expect(await screen.findByText("commit 90000")).toBeInTheDocument();
  await act(async () => new Promise((r) => setTimeout(r, 10)));
  expect(el.scrollTop).toBe(0);
  expect(screen.getByText("commit 0").closest("[role=option]")).toHaveStyle({ top: "24px" });
});

test("repo_changed_without_the_anchor_commit_keeps_scroll_top_clamped", async () => {
  serve(1000);
  render(<Harness onSelect={() => {}} />);
  await screen.findByText("commit 0");
  const el = screen.getByRole("listbox");
  act(() => {
    el.scrollTop = 900 * 24;
  });
  await screen.findByText("commit 910");
  vi.mocked(api.graphOpen).mockResolvedValue(summary(100, noFilter, 2));
  vi.mocked(api.graphRows).mockImplementation(async (_r, start, count) => fakePage(2, start, count, 100));
  vi.mocked(api.graphRowOf).mockResolvedValue(null);
  await repoChanged({ root: ROOT, generation: 2, refs: true, worktree: false });
  await waitFor(() => expect(el.scrollTop).toBe(100 * 24 - VIEWPORT));
});

test("repo_changed_for_another_repo_or_for_the_worktree_only_is_ignored", async () => {
  serve(100);
  render(<Harness onSelect={() => {}} />);
  await screen.findByText("commit 0");
  await repoChanged({ root: "/other", generation: 5, refs: true, worktree: false });
  await repoChanged({ root: ROOT, generation: 1, refs: false, worktree: true });
  await act(async () => new Promise((r) => setTimeout(r, 10)));
  expect(api.graphOpen).toHaveBeenCalledTimes(1);
});

test("selection_is_cleared_when_its_commit_is_gone", async () => {
  serve(1000);
  const onSelect = vi.fn();
  render(<Harness onSelect={onSelect} />);
  await screen.findByText("commit 3");
  fireEvent.click(option(3));
  vi.mocked(api.graphOpen).mockResolvedValue(summary(999, noFilter, 2));
  vi.mocked(api.graphRows).mockImplementation(async (_r, start, count) => fakePage(2, start, count, 999));
  vi.mocked(api.graphRowOf).mockResolvedValue(null);
  await repoChanged({ root: ROOT, generation: 2, refs: true, worktree: false });
  await waitFor(() => expect(onSelect).toHaveBeenLastCalledWith(null));
  await screen.findByText("commit 3");
  expect(screen.queryAllByRole("option", { selected: true })).toHaveLength(0);
});

test("a_late_selection_remap_does_not_override_a_newer_selection", async () => {
  serve(1000);
  const onSelect = vi.fn();
  render(<Harness onSelect={onSelect} />);
  await screen.findByText("commit 3");
  fireEvent.click(option(3));
  const remap = deferred<number | null>();
  vi.mocked(api.graphOpen).mockResolvedValue(summary(1002, noFilter, 2));
  vi.mocked(api.graphRows).mockImplementation(async (_r, start, count) => shiftedPage(2, start, count, 1002, 2));
  vi.mocked(api.graphRowOf).mockImplementation((_r, sha) =>
    sha === fakeRow(3).sha ? remap.promise : Promise.resolve(sha === fakeRow(0).sha ? 2 : null),
  );
  await repoChanged({ root: ROOT, generation: 2, refs: true, worktree: false });
  await waitFor(() => expect(screen.getByRole("listbox").querySelector(".graph-spacer")).toHaveStyle({ height: `${1002 * 24}px` }));
  await screen.findByText("commit 5"); // row 7 in the new generation
  fireEvent.click(option(5));
  await act(async () => remap.resolve(5));
  expect(option(5)).toHaveAttribute("aria-selected", "true");
  expect(option(3)).toHaveAttribute("aria-selected", "false");
  expect(onSelect).toHaveBeenLastCalledWith(fakeRow(5).sha);
});

test("an_older_summary_never_replaces_a_newer_one", async () => {
  const late = deferred<GraphSummary>();
  vi.mocked(api.graphOpen).mockReturnValue(late.promise);
  vi.mocked(api.graphRows).mockImplementation(async (_r, start, count) => fakePage(3, start, count, 5));
  const props = { root: ROOT, selectedSha: null, onSelect: () => {}, jumpTo: null, onJumpMissing: () => {} };
  const view = render(<GraphPane {...props} />);
  view.rerender(<GraphPane {...props} pushed={{ root: ROOT, summary: summary(5, noFilter, 3) }} />);
  expect(await screen.findByText("commit 4")).toBeInTheDocument();
  await act(async () => late.resolve(summary(1000, noFilter, 1)));
  expect(screen.getByRole("listbox").querySelector(".graph-spacer")).toHaveStyle({ height: `${5 * 24}px` });
  expect(screen.getByText("commit 4")).toBeInTheDocument();
});

test("wip_row_shows_label_and_selects", async () => {
  serve(10);
  const onSelect = vi.fn();
  const { rerender } = render(
    <GraphPane
      root={ROOT}
      selectedSha={null}
      onSelect={() => {}}
      jumpTo={null}
      onJumpMissing={() => {}}
      wip={{ label: "3 changes", selected: false, onSelect }}
    />,
  );
  await screen.findByText("commit 0");
  const row = screen.getByRole("button", { name: /3 changes/ });
  expect(row).toHaveTextContent("WIP");
  expect(row).toHaveAttribute("aria-pressed", "false");
  fireEvent.click(row);
  expect(onSelect).toHaveBeenCalledTimes(1);

  rerender(
    <GraphPane
      root={ROOT}
      selectedSha={null}
      onSelect={() => {}}
      jumpTo={null}
      onJumpMissing={() => {}}
      wip={{ label: "Working copy clean", selected: true, onSelect }}
    />,
  );
  expect(screen.getByRole("button", { name: /Working copy clean/ })).toHaveAttribute("aria-pressed", "true");
});

test("⌘F does not open the find bar while the graph is covered (shortcuts off) and works again after", async () => {
  serve(1000);
  const props = { root: ROOT, selectedSha: null, onSelect: () => {}, jumpTo: null, onJumpMissing: () => {} };
  const view = render(<GraphPane {...props} shortcuts={false} />);
  await screen.findByText("commit 0");
  fireEvent.keyDown(window, { key: "f", metaKey: true });
  expect(screen.queryByRole("searchbox", { name: "Find commits" })).toBeNull();
  view.rerender(<GraphPane {...props} shortcuts />);
  fireEvent.keyDown(window, { key: "f", metaKey: true });
  expect(screen.getByRole("searchbox", { name: "Find commits" })).toBeInTheDocument();
});

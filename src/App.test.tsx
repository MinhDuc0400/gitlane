// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { FileChange, GraphRow, TabsView, WorkingStatus } from "./types";
import type { MenuEntry } from "./menu";
import type { FileViewState } from "./fileview/FileView";

vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn(), ask: vi.fn(), save: vi.fn() }));
const listeners: Record<string, (e?: { payload: unknown }) => void> = {};
const subscribers: Record<string, Set<(e?: { payload: unknown }) => void>> = {};
vi.mock("@tauri-apps/api/event", () => ({
  // Several components listen to the same event: `listeners[name]` fans out to all of them.
  listen: vi.fn(async (name: string, cb: (e?: { payload: unknown }) => void) => {
    const set = (subscribers[name] ??= new Set());
    set.add(cb);
    listeners[name] = (e) => set.forEach((f) => f(e));
    return () => {
      set.delete(cb);
      if (set.size === 0) delete listeners[name];
    };
  }),
}));
vi.mock("./api", () => ({
  getTabs: vi.fn(),
  openRepoTab: vi.fn(),
  closeTab: vi.fn(),
  setActiveTab: vi.fn(),
  refreshTab: vi.fn(),
  openInEditor: vi.fn(),
  revealInFinder: vi.fn(),
  graphSetFilter: vi.fn(),
  createPatch: vi.fn(),
  sidePanel: vi.fn(),
  runOp: vi.fn(),
  opCancel: vi.fn(),
  workingStatus: vi.fn(),
  perfDiffTarget: vi.fn(),
  reportPerf: vi.fn(),
  commitFiles: vi.fn(),
  rewriteInfo: vi.fn(),
  commitDetails: vi.fn(),
  rebasePlan: vi.fn(),
  conflictFiles: vi.fn(),
  conflictDoc: vi.fn(),
  fileHistory: vi.fn(),
  fileBlame: vi.fn(),
}));
vi.mock("./menu", () => ({ showContextMenu: vi.fn() }));
vi.mock("@tauri-apps/plugin-clipboard-manager", () => ({ writeText: vi.fn() }));
vi.mock("./details/CommitDetails", () => ({
  CommitDetails: (props: (typeof detailsProps)[number]) => {
    detailsProps.push(props);
    return <div data-testid="details" />;
  },
}));
const wipPanelProps: { onOpenFile: (f: unknown, staged: boolean) => void; onOpenConflict: (f: unknown) => void; onFileView?: (s: FileViewState) => void }[] = [];
vi.mock("./wip/WipPanel", () => ({
  WipPanel: (props: { root: string; onOpenFile: (f: unknown, staged: boolean) => void; onOpenConflict: (f: unknown) => void; onFileView?: (s: FileViewState) => void }) => {
    wipPanelProps.push(props);
    return <div data-testid="wip-panel">{props.root}</div>;
  },
}));
const diffProps: { source: unknown; run?: unknown; reloadKey?: number; initialForce?: boolean; onLoaded?: () => void }[] = [];
vi.mock("./diff/DiffView", () => ({
  DiffView: (props: { onClose: () => void; source: unknown; run?: unknown; reloadKey?: number; initialForce?: boolean; onLoaded?: () => void }) => {
    diffProps.push(props);
    return <button data-testid="diff" onClick={props.onClose} />;
  },
}));
const conflictProps: { root: string; file: unknown; run: unknown; onClose: () => void }[] = [];
// Each mount stands for a fresh `conflictDoc` load in the real view.
const conflictMounts: string[] = [];
vi.mock("./conflicts/ConflictView", async () => {
  const { useEffect } = await import("react");
  return {
    ConflictView: (props: (typeof conflictProps)[number]) => {
      conflictProps.push(props);
      const path = (props.file as { path: string }).path;
      useEffect(() => {
        conflictMounts.push(path);
      }, []);
      return <button data-testid="conflict" onClick={props.onClose} />;
    },
  };
});
const detailsProps: { sha: string; onOpenFile: (f: unknown, p: number | null) => void; onJump: (s: string) => void; onFileView?: (s: FileViewState) => void }[] = [];

type SideProps = {
  data: { local: unknown[] } | null;
  filter: { solo: string[]; hidden: string[] };
  onJump: (sha: string) => void;
  onShowCommit: (sha: string) => void;
  onSetFilter: (f: { solo: string[]; hidden: string[] }) => void;
  onOpenRepo: (path: string) => void;
  onCollapse?: () => void;
};
const sideProps: SideProps[] = [];
vi.mock("./sidebar/SidePanel", () => ({
  SidePanel: (props: SideProps) => {
    sideProps.push(props);
    return <div data-testid="side-panel" />;
  },
}));
const lastSide = () => sideProps[sideProps.length - 1];

const graphPaneProps: { root: string; wip?: { label: string; selected: boolean; onSelect: () => void } | null; pushed: { root: string; summary: unknown } | null; onFilterChange: (f: { solo: string[]; hidden: string[] }) => void; onJumpMissing: (sha: string) => void; onSelect: (sha: string | null) => void; rowMenu?: (row: GraphRow) => Promise<MenuEntry[]>; jumpTo: { sha: string; nonce: number } | null }[] = [];
vi.mock("./graph/GraphPane", () => ({
  GraphPane: (props: (typeof graphPaneProps)[number]) => {
    graphPaneProps.push(props);
    return <div data-testid="graph-pane" />;
  },
}));

const lastPane = () => graphPaneProps[graphPaneProps.length - 1];

import App from "./App";
import * as api from "./api";
import { ask } from "@tauri-apps/plugin-dialog";
import { setPlatformForTest } from "./keys/platform";
import { showContextMenu } from "./menu";

const wipStatus = (over: Partial<WorkingStatus> = {}): WorkingStatus => ({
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

beforeEach(() => {
  localStorage.clear();
  vi.mocked(api.workingStatus).mockResolvedValue(wipStatus());
  vi.mocked(api.conflictFiles).mockReset().mockResolvedValue([]);
  vi.mocked(api.rewriteInfo).mockResolvedValue({
    branch: "main", is_head: false, children: 1,
    edit_blocked: null, move_down_blocked: null, children_blocked: null, onto_blocked: null,
  });
});
afterEach(cleanup);

const one = (name: string): TabsView => ({
  tabs: [{ path: `/${name}`, repo: null, error: `err ${name}` }],
  active: 0,
});

function deferred<T>() {
  let resolve!: (v: T) => void;
  const promise = new Promise<T>((r) => (resolve = r));
  return { promise, resolve };
}

test("a slower older response does not overwrite a newer one", async () => {
  vi.mocked(api.getTabs).mockResolvedValueOnce(one("initial"));
  render(<App />);
  const tab = await screen.findByRole("tab", { name: /initial/ });

  const older = deferred<TabsView>();
  const newer = deferred<TabsView>();
  vi.mocked(api.setActiveTab).mockReturnValueOnce(older.promise).mockReturnValueOnce(newer.promise);
  fireEvent.click(tab);
  fireEvent.click(tab);

  await act(async () => newer.resolve(one("newer")));
  await act(async () => older.resolve(one("older")));

  expect(screen.getByRole("tab", { name: /newer/ })).toBeInTheDocument();
  expect(screen.queryByRole("tab", { name: /older/ })).toBeNull();
});

test("error banner clears after a successful action", async () => {
  vi.mocked(api.getTabs).mockResolvedValueOnce(one("initial"));
  render(<App />);
  const tab = await screen.findByRole("tab", { name: /initial/ });
  vi.mocked(api.setActiveTab).mockRejectedValueOnce("boom stderr");
  fireEvent.click(tab);
  expect(await screen.findByRole("alert")).toHaveTextContent("boom stderr");
  vi.mocked(api.setActiveTab).mockResolvedValueOnce(one("initial"));
  fireEvent.click(tab);
  await act(async () => {});
  expect(screen.queryByRole("alert")).toBeNull();
});

test("close passes the tab path and tabs-changed reloads the tabs", async () => {
  const two: TabsView = {
    tabs: [
      { path: "/a", repo: null, error: "err a" },
      { path: "/b", repo: null, error: "err b" },
    ],
    active: 0,
  };
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(two);
  vi.mocked(api.closeTab).mockResolvedValueOnce(one("a"));
  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: "Close b" }));
  expect(api.closeTab).toHaveBeenCalledWith("/b");

  vi.mocked(api.getTabs).mockClear().mockResolvedValueOnce(one("fromsecond"));
  await vi.waitFor(() => expect(listeners["tabs-changed"]).toBeDefined());
  await act(async () => listeners["tabs-changed"]());
  expect(api.getTabs).toHaveBeenCalledTimes(1);
  expect(await screen.findByRole("tab", { name: /fromsecond/ })).toBeInTheDocument();
});

test("repo tab shows the graph layout and a missing jump target raises a toast", async () => {
  const repoTab: TabsView = {
    tabs: [
      {
        path: "/r",
        repo: { root: "/r", git_dir: "/r/.git", name: "r", head: { kind: "Branch", name: "main" } },
        error: null,
      },
    ],
    active: 0,
  };
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  render(<App />);
  await screen.findByTestId("graph-pane");
  expect(lastPane().root).toBe("/r");
  expect(screen.getByRole("complementary", { name: "Side panel" })).toBeInTheDocument();
  expect(screen.getByRole("complementary", { name: "Details" })).toBeInTheDocument();

  vi.useFakeTimers();
  try {
    act(() => lastPane().onJumpMissing("abc"));
    expect(screen.getByRole("status")).toHaveTextContent("Commit is not in the graph");
    expect(screen.queryByRole("alert")).toBeNull();
    act(() => vi.advanceTimersByTime(4000));
    expect(screen.queryByRole("status")).toBeNull();
  } finally {
    vi.useRealTimers();
  }
});

const openRepo = async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce({
    tabs: [
      {
        path: "/r",
        repo: { root: "/r", git_dir: "/r/.git", name: "r", head: { kind: "Branch", name: "main" } },
        error: null,
      },
    ],
    active: 0,
  });
  render(<App />);
  await screen.findByTestId("graph-pane");
  return document.querySelector<HTMLElement>(".repo-layout")!;
};

test("the side panel collapses to a strip and expands again; the panel stays mounted", async () => {
  const layout = await openRepo();
  expect(screen.queryByRole("toolbar", { name: "Side panel, collapsed" })).toBeNull();
  expect(layout.style.getPropertyValue("--side-w")).toBe("240px");

  act(() => lastSide().onCollapse!());
  expect(screen.getByRole("toolbar", { name: "Side panel, collapsed" })).toBeInTheDocument();
  expect(layout).toHaveClass("side-collapsed");
  expect(layout.style.getPropertyValue("--side-w")).toBe("40px");
  expect(screen.getByTestId("side-panel").parentElement).toHaveAttribute("hidden");
  expect(screen.queryByRole("separator", { name: "Resize side panel" })).toBeNull();
  expect(localStorage.getItem("gitlane.sidebar.collapsed")).toBe("1");

  fireEvent.click(screen.getByRole("button", { name: "Show side panel" }));
  expect(screen.queryByRole("toolbar", { name: "Side panel, collapsed" })).toBeNull();
  expect(screen.getByTestId("side-panel").parentElement).not.toHaveAttribute("hidden");
  expect(layout.style.getPropertyValue("--side-w")).toBe("240px");
  expect(localStorage.getItem("gitlane.sidebar.collapsed")).toBe("0");
});

test("the side panel shortcut toggles it, and a saved collapsed state is restored", async () => {
  const layout = await openRepo();
  fireEvent.keyDown(document.body, { key: "\\", metaKey: true });
  expect(layout).toHaveClass("side-collapsed");
  fireEvent.keyDown(document.body, { key: "\\", metaKey: true });
  expect(layout).not.toHaveClass("side-collapsed");
  cleanup();

  localStorage.setItem("gitlane.sidebar.collapsed", "1");
  const again = await openRepo();
  expect(again).toHaveClass("side-collapsed");
});

test("both side panels resize from the keyboard, are remembered and keep the commit list a minimum width", async () => {
  const layout = await openRepo();
  const left = screen.getByRole("separator", { name: "Resize side panel" });
  fireEvent.keyDown(left, { key: "ArrowRight" });
  expect(layout.style.getPropertyValue("--side-w")).toBe("256px");
  expect(localStorage.getItem("gitlane.sidebar.width")).toBe("256");

  const right = screen.getByRole("separator", { name: "Resize details panel" });
  fireEvent.keyDown(right, { key: "ArrowLeft", shiftKey: true });
  expect(layout.style.getPropertyValue("--details-w")).toBe("384px");
  expect(localStorage.getItem("gitlane.details.width")).toBe("384");

  // The window is 1024 wide in jsdom: 1024 - 384 - 320 leaves at most 320 for the left panel.
  for (let i = 0; i < 10; i++) fireEvent.keyDown(left, { key: "ArrowRight", shiftKey: true });
  expect(Number(layout.style.getPropertyValue("--side-w").replace("px", ""))).toBeLessThanOrEqual(320);

  fireEvent.doubleClick(left);
  expect(layout.style.getPropertyValue("--side-w")).toBe("240px");
});

test("saved panel widths are applied when a repository opens", async () => {
  localStorage.setItem("gitlane.sidebar.width", "300");
  localStorage.setItem("gitlane.details.width", "400");
  const layout = await openRepo();
  expect(layout.style.getPropertyValue("--side-w")).toBe("300px");
  expect(layout.style.getPropertyValue("--details-w")).toBe("400px");
});

test("a missing jump target with a filter active blames the filter", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  render(<App />);
  await screen.findByTestId("graph-pane");
  act(() => lastPane().onFilterChange({ solo: [], hidden: ["refs/heads/x"] }));
  act(() => lastPane().onJumpMissing("abc"));
  expect(await screen.findByRole("status")).toHaveTextContent("Commit is hidden by the current filter");
});

const repoTab: TabsView = {
  tabs: [
    {
      path: "/r",
      repo: { root: "/r", git_dir: "/r/.git", name: "r", head: { kind: "Branch", name: "main" } },
      error: null,
    },
  ],
  active: 0,
};

test("opening a file shows the diff over a still-mounted graph; closing or changing commit returns", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  render(<App />);
  await screen.findByTestId("graph-pane");
  act(() => lastPane().onSelect("a".repeat(40)));
  const details = () => detailsProps[detailsProps.length - 1];
  expect(details().sha).toBe("a".repeat(40));

  act(() => details().onOpenFile({ path: "x" }, 2));
  expect(screen.getByTestId("diff")).toBeInTheDocument();
  expect(screen.getByTestId("graph-pane").parentElement).toHaveClass("hidden");

  fireEvent.click(screen.getByTestId("diff")); // onClose
  expect(screen.queryByTestId("diff")).toBeNull();
  expect(screen.getByTestId("graph-pane").parentElement).not.toHaveClass("hidden");

  act(() => details().onOpenFile({ path: "x" }, null));
  act(() => lastPane().onSelect("b".repeat(40)));
  expect(screen.queryByTestId("diff")).toBeNull();
});

test("opening a working-copy file shows its diff with the WIP source and ops", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  render(<App />);
  await screen.findByTestId("graph-pane");
  act(() => lastPane().wip!.onSelect());
  await screen.findByTestId("wip-panel");
  const file = { path: "x.ts", old_path: null, status: "Modified" };
  act(() => wipPanelProps[wipPanelProps.length - 1].onOpenFile(file, true));
  expect(screen.getByTestId("diff")).toBeInTheDocument();
  const last = diffProps[diffProps.length - 1];
  expect(last.source).toEqual({ kind: "wip", file, staged: true });
  expect(typeof last.run).toBe("function");
  expect(screen.getByTestId("graph-pane").parentElement).toHaveClass("hidden");
});

test("only a working-copy diff reloads on working-status changes; a commit diff gets no reloadKey", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  render(<App />);
  await screen.findByTestId("graph-pane");
  act(() => lastPane().onSelect("a".repeat(40)));
  act(() => detailsProps[detailsProps.length - 1].onOpenFile({ path: "x" }, 2));
  expect(screen.getByTestId("diff")).toBeInTheDocument();
  expect(diffProps[diffProps.length - 1].reloadKey).toBeUndefined();
  fireEvent.click(screen.getByTestId("diff")); // onClose

  act(() => lastPane().wip!.onSelect());
  await screen.findByTestId("wip-panel");
  const file = { path: "x.ts", old_path: null, status: "Modified" };
  act(() => wipPanelProps[wipPanelProps.length - 1].onOpenFile(file, false));
  expect(typeof diffProps[diffProps.length - 1].reloadKey).toBe("number");
});

test("the graph's shortcuts are off while a diff covers it", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  render(<App />);
  await screen.findByTestId("graph-pane");
  expect((lastPane() as { shortcuts?: boolean }).shortcuts).toBe(true);
  act(() => lastPane().wip!.onSelect());
  await screen.findByTestId("wip-panel");
  act(() => wipPanelProps[wipPanelProps.length - 1].onOpenFile({ path: "x", old_path: null, status: "Modified" }, false));
  expect((lastPane() as { shortcuts?: boolean }).shortcuts).toBe(false);
  fireEvent.click(screen.getByTestId("diff"));
  expect((lastPane() as { shortcuts?: boolean }).shortcuts).toBe(true);
});

test("a parent link jumps through jumpTo with a fresh nonce each time", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  render(<App />);
  await screen.findByTestId("graph-pane");
  act(() => lastPane().onSelect("a".repeat(40)));
  const details = () => detailsProps[detailsProps.length - 1];
  act(() => details().onJump("p".repeat(40)));
  expect(lastPane().jumpTo).toEqual({ sha: "p".repeat(40), nonce: 1 });
  act(() => details().onJump("p".repeat(40)));
  expect(lastPane().jumpTo).toEqual({ sha: "p".repeat(40), nonce: 2 });
});

test("tab right-click menu says Show in Explorer on Windows", async () => {
  setPlatformForTest("other");
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  vi.mocked(showContextMenu).mockResolvedValue(undefined);
  render(<App />);
  fireEvent.contextMenu(await screen.findByRole("tab", { name: "r" }));
  const items = vi.mocked(showContextMenu).mock.calls[0][0];
  expect(items.map((i) => i.label)).toEqual(["Open in editor", "Show in Explorer", "Close tab"]);
});

test("tab right-click menu opens in editor, reveals and closes", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  vi.mocked(showContextMenu).mockResolvedValue(undefined);
  vi.mocked(api.openInEditor).mockResolvedValue(undefined);
  vi.mocked(api.revealInFinder).mockRejectedValue("File not found: /r");
  vi.mocked(api.closeTab).mockResolvedValue({ tabs: [], active: null });
  render(<App />);
  fireEvent.contextMenu(await screen.findByRole("tab", { name: "r" }));
  const items = vi.mocked(showContextMenu).mock.calls[0][0];
  expect(items.map((i) => i.label)).toEqual(["Open in editor", "Reveal in Finder", "Close tab"]);
  items[0].action!();
  expect(api.openInEditor).toHaveBeenCalledWith("/r");
  items[1].action!();
  expect(await screen.findByRole("status")).toHaveTextContent("File not found: /r");
  items[2].action!();
  expect(api.closeTab).toHaveBeenCalledWith("/r");
});

test("side panel: loads data, jumps, shows stash commits and opens worktrees", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  vi.mocked(api.sidePanel).mockResolvedValue({ local: [{} as never], remote: [], tags: [], stashes: [], worktrees: [], errors: [] });
  vi.mocked(api.openRepoTab).mockResolvedValue(one("wt"));
  render(<App />);
  await screen.findByTestId("side-panel");
  await vi.waitFor(() => expect(lastSide().data?.local).toHaveLength(1));
  expect(api.sidePanel).toHaveBeenCalledWith("/r");

  act(() => lastSide().onJump("a".repeat(40)));
  expect(lastPane().jumpTo).toEqual({ sha: "a".repeat(40), nonce: 1 });

  act(() => lastSide().onShowCommit("s".repeat(40)));
  expect(detailsProps[detailsProps.length - 1].sha).toBe("s".repeat(40));

  await act(async () => lastSide().onOpenRepo("/wt"));
  expect(api.openRepoTab).toHaveBeenCalledWith("/wt");
});

test("side panel filter changes reach the graph, and the graph's own changes reach the panel", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  vi.mocked(api.sidePanel).mockResolvedValue({ local: [], remote: [], tags: [], stashes: [], worktrees: [], errors: [] });
  const filter = { solo: ["refs/heads/main"], hidden: [] };
  const summary = { generation: 2, len: 3, width: 1, filter };
  vi.mocked(api.graphSetFilter).mockResolvedValue(summary);
  render(<App />);
  await screen.findByTestId("side-panel");

  await act(async () => lastSide().onSetFilter(filter));
  expect(api.graphSetFilter).toHaveBeenCalledWith("/r", filter);
  expect(lastPane().pushed).toEqual({ root: "/r", summary });
  expect(lastSide().filter).toEqual(filter);
  await vi.waitFor(() => expect(api.sidePanel).toHaveBeenCalledTimes(2)); // reloaded after the change

  act(() => lastPane().onFilterChange({ solo: [], hidden: [] })); // e.g. the chip's Clear
  expect(lastSide().filter).toEqual({ solo: [], hidden: [] });
});

test("a failed filter change toasts the error", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  vi.mocked(api.sidePanel).mockResolvedValue({ local: [], remote: [], tags: [], stashes: [], worktrees: [], errors: [] });
  vi.mocked(api.graphSetFilter).mockRejectedValue("filter boom");
  render(<App />);
  await screen.findByTestId("side-panel");
  await act(async () => lastSide().onSetFilter({ solo: ["refs/heads/x"], hidden: [] }));
  expect(screen.getByRole("status")).toHaveTextContent("filter boom");
});

test("repo-changed with ref changes refreshes the active tab and the side panel only", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  vi.mocked(api.sidePanel).mockClear().mockResolvedValue({ local: [], remote: [], tags: [], stashes: [], worktrees: [], errors: [] });
  vi.mocked(api.refreshTab).mockReset().mockResolvedValue(repoTab);
  render(<App />);
  await screen.findByTestId("side-panel");
  await vi.waitFor(() => expect(api.sidePanel).toHaveBeenCalledTimes(1));
  await vi.waitFor(() => expect(listeners["repo-changed"]).toBeDefined());

  const emit = (payload: { root: string; refs: boolean; worktree: boolean }) =>
    act(async () => listeners["repo-changed"]({ payload: { generation: 7, ...payload } }));
  await emit({ root: "/other", refs: true, worktree: false });
  await emit({ root: "/r", refs: false, worktree: true });
  expect(api.refreshTab).not.toHaveBeenCalled();
  expect(api.sidePanel).toHaveBeenCalledTimes(1);

  act(() => lastPane().onSelect("a".repeat(40)));
  await emit({ root: "/r", refs: true, worktree: false });
  expect(api.refreshTab).toHaveBeenCalledWith("/r");
  await vi.waitFor(() => expect(api.sidePanel).toHaveBeenCalledTimes(2));
  // The selection is kept by sha; the graph clears it if the commit is gone.
  expect(detailsProps[detailsProps.length - 1].sha).toBe("a".repeat(40));
  act(() => lastPane().onSelect(null));
  expect(screen.queryByTestId("details")).toBeNull();
});

const named = (name: string): TabsView => ({
  tabs: [{ ...repoTab.tabs[0], repo: { ...repoTab.tabs[0].repo!, name } }],
  active: 0,
});

async function repoTabWithListener() {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  vi.mocked(api.sidePanel).mockResolvedValue({ local: [], remote: [], tags: [], stashes: [], worktrees: [], errors: [] });
  vi.mocked(api.refreshTab).mockReset();
  vi.mocked(api.setActiveTab).mockReset();
  render(<App />);
  const tab = await screen.findByRole("tab", { name: /r/ });
  await vi.waitFor(() => expect(listeners["repo-changed"]).toBeDefined());
  return tab;
}
const emitRefs = () =>
  act(async () => listeners["repo-changed"]({ payload: { root: "/r", generation: 7, refs: true, worktree: false } }));

test("watcher_refresh_does_not_override_tab_click", async () => {
  const tab = await repoTabWithListener();
  const click = deferred<TabsView>();
  vi.mocked(api.setActiveTab).mockReturnValueOnce(click.promise);
  vi.mocked(api.refreshTab).mockResolvedValueOnce(named("from-refresh"));
  fireEvent.click(tab);
  await emitRefs();
  await act(async () => click.resolve(named("from-click")));
  expect(screen.getByRole("tab", { name: /from-click/ })).toBeInTheDocument();
  expect(screen.queryByRole("tab", { name: /from-refresh/ })).toBeNull();
});

test("watcher_refresh_keeps_error_banner", async () => {
  const tab = await repoTabWithListener();
  vi.mocked(api.setActiveTab).mockRejectedValueOnce("click failed");
  fireEvent.click(tab);
  expect(await screen.findByRole("alert")).toHaveTextContent("click failed");

  vi.mocked(api.refreshTab).mockResolvedValueOnce(named("refreshed"));
  await emitRefs();
  expect(await screen.findByRole("tab", { name: /refreshed/ })).toBeInTheDocument();
  expect(screen.getByRole("alert")).toHaveTextContent("click failed");

  // A failing watcher refresh shows no banner of its own.
  fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
  vi.mocked(api.refreshTab).mockRejectedValueOnce("watch failed");
  await emitRefs();
  expect(screen.queryByRole("alert")).toBeNull();
});

test("wip_selection_swaps_details", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  vi.mocked(api.workingStatus).mockResolvedValue(
    wipStatus({ unstaged: [{ path: "a", old_path: null, status: "Modified" }], conflicted: [{ path: "c", old_path: null, status: "Conflicted" }] }),
  );
  render(<App />);
  await screen.findByTestId("graph-pane");
  await vi.waitFor(() => expect(lastPane().wip?.label).toBe("2 changes"));
  expect(lastPane().wip?.selected).toBe(false);

  act(() => lastPane().onSelect("a".repeat(40)));
  expect(screen.getByTestId("details")).toBeInTheDocument();
  expect(screen.queryByTestId("wip-panel")).toBeNull();

  act(() => lastPane().wip!.onSelect());
  expect(screen.getByTestId("wip-panel")).toHaveTextContent("/r");
  expect(screen.queryByTestId("details")).toBeNull();
  expect(lastPane().wip?.selected).toBe(true);

  act(() => lastPane().onSelect("b".repeat(40)));
  expect(screen.getByTestId("details")).toBeInTheDocument();
  expect(screen.queryByTestId("wip-panel")).toBeNull();
});

test("a clean working copy says so", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  render(<App />);
  await screen.findByTestId("graph-pane");
  await vi.waitFor(() => expect(lastPane().wip?.label).toBe("Working copy clean"));
});

test("the wip label is singular for one change", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  vi.mocked(api.workingStatus).mockResolvedValue(wipStatus({ staged: [{ path: "a", old_path: null, status: "Added" }] }));
  render(<App />);
  await screen.findByTestId("graph-pane");
  await vi.waitFor(() => expect(lastPane().wip?.label).toBe("1 change"));
});

test("a rejected push toasts a Force push… action that stays 8 s and confirms first", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  vi.mocked(api.runOp).mockReset().mockRejectedValue(" ! [rejected]        main -> main (non-fast-forward)");
  vi.mocked(api.workingStatus).mockResolvedValue(wipStatus({ upstream: "origin/main" }));
  render(<App />);
  await screen.findByTestId("graph-pane");
  const flush = () => act(async () => {});
  vi.useFakeTimers();
  try {
    fireEvent.click(screen.getByRole("button", { name: "Push" }));
    await flush();
    await flush();
    expect(screen.getByRole("status")).toHaveTextContent("Push was rejected.");
    act(() => vi.advanceTimersByTime(4000));
    expect(screen.getByRole("status")).toHaveTextContent("Push was rejected.");
    act(() => vi.advanceTimersByTime(4000));
    expect(screen.queryByRole("status")).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Push" }));
    await flush();
    await flush();
    vi.mocked(ask).mockResolvedValueOnce(true);
    vi.mocked(api.runOp).mockResolvedValueOnce({ message: "Pushed main", restore: null, open_path: null, skipped: false });
    fireEvent.click(screen.getByRole("button", { name: "Force push…" }));
    await flush();
    await flush();
    expect(ask).toHaveBeenCalledWith(
      "Force push main? This overwrites origin/main on the remote. It is refused if the remote has commits you haven't integrated.",
      expect.objectContaining({ okLabel: "Force push" }),
    );
    expect(api.runOp).toHaveBeenLastCalledWith("/r", expect.any(Number), { kind: "Push", force: true });
    expect(screen.getByRole("status")).toHaveTextContent("Pushed main");
  } finally {
    vi.useRealTimers();
  }
});

const flushAll = () => act(async () => {});
const done = (over: object) => ({ message: null, restore: null, open_path: null, skipped: false, ...over });

test("a result with a restore point toasts an action that runs Restore { point }, and the commit menu offers it", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  vi.mocked(api.workingStatus).mockResolvedValue(wipStatus({ head: "after1" }));
  const point = { label: "Reset main", before: "before1", after: "after1", branch: "refs/heads/main", mode: "Mixed" as const };
  vi.mocked(api.runOp).mockReset().mockResolvedValueOnce(done({ restore: point }));
  render(<App />);
  await screen.findByTestId("graph-pane");
  await vi.waitFor(() => expect(lastPane().wip).toBeTruthy());
  const row = { sha: "f".repeat(40), summary: "s" } as GraphRow;
  expect((await lastPane().rowMenu!(row)).map((i) => i.label)).not.toContain("Restore previous state (Reset main)");

  fireEvent.click(screen.getByRole("button", { name: "Pull" }));
  await flushAll();
  await flushAll();
  // Any op carrying a restore point stores it; Pull is just the nearest button to drive one.
  const status = screen.getByRole("status");
  expect(status).toHaveTextContent("Reset main done.");
  expect((await lastPane().rowMenu!(row)).map((i) => i.label)).toContain("Restore previous state (Reset main)");

  vi.mocked(api.runOp).mockResolvedValueOnce(done({}));
  fireEvent.click(screen.getByRole("button", { name: "Restore previous state" }));
  await flushAll();
  expect(api.runOp).toHaveBeenLastCalledWith("/r", expect.any(Number), { kind: "Restore", point });
});

test("an op cancelled after HEAD moved stores its restore point, with no error banner", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  vi.mocked(api.workingStatus).mockResolvedValue(wipStatus({ head: "after1" }));
  const point = { label: "Reset main", before: "before1", after: "after1", branch: "refs/heads/main", mode: "Mixed" as const };
  vi.mocked(api.runOp).mockReset().mockRejectedValueOnce({ message: "Cancelled", restore: point });
  render(<App />);
  await screen.findByTestId("graph-pane");
  await vi.waitFor(() => expect(lastPane().wip).toBeTruthy());
  const row = { sha: "f".repeat(40), summary: "s" } as GraphRow;
  fireEvent.click(screen.getByRole("button", { name: "Pull" }));
  await flushAll();
  await flushAll();
  // The panel says "Cancelled"; there is no error banner.
  expect(screen.getAllByRole("alert").map((a) => a.className)).toEqual(["op-panel-error"]);
  expect((await lastPane().rowMenu!(row)).map((i) => i.label)).toContain("Restore previous state (Reset main)");
});

test("a rewrite flow's message and its restore point share one toast", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  const point = { label: "move commit", before: "b1", after: "a1", branch: "refs/heads/main", mode: "Keep" as const };
  vi.mocked(api.runOp).mockReset().mockResolvedValueOnce(done({ message: "Moved fffffff up.", restore: point }));
  render(<App />);
  await screen.findByTestId("graph-pane");
  await vi.waitFor(() => expect(lastPane().wip).toBeTruthy());
  const row = { sha: "f".repeat(40), summary: "s" } as GraphRow;
  const items = await lastPane().rowMenu!(row);
  items.find((i) => i.label === "Move commit up")!.action!();
  await flushAll();
  await flushAll();
  expect(api.runOp).toHaveBeenLastCalledWith("/r", expect.any(Number), {
    kind: "EditCommit", sha: row.sha, edit: { type: "MoveUp" }, autostash: false,
  });
  const status = screen.getByRole("status");
  expect(status).toHaveTextContent("Moved fffffff up.");
  expect(screen.getByRole("button", { name: "Restore previous state" })).toBeInTheDocument();
});

test("the banner's Continue shows a finished rebase's message with Restore, and a plain message alone", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  vi.mocked(api.workingStatus).mockResolvedValue(
    wipStatus({ operation: { kind: "Rebase", step: 1, total: 2, head_name: "main" } }),
  );
  const point = { label: "interactive rebase", before: "b1", after: "a1", branch: "refs/heads/main", mode: "Keep" as const };
  vi.mocked(api.runOp).mockReset().mockResolvedValueOnce(done({ message: "Rebased main.", restore: point }));
  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: "Continue" }));
  await flushAll();
  await flushAll();
  expect(api.runOp).toHaveBeenLastCalledWith("/r", expect.any(Number), { kind: "Continue" });
  expect(screen.getByRole("status")).toHaveTextContent("Rebased main.");
  expect(screen.getByRole("button", { name: "Restore previous state" })).toBeInTheDocument();

  // A message without a restore point (a rebase Gitlane did not start) is shown too.
  vi.mocked(api.runOp).mockResolvedValueOnce(done({ message: "Stash conflicted." }));
  fireEvent.click(screen.getByRole("button", { name: "Continue" }));
  await flushAll();
  await flushAll();
  expect(screen.getByRole("status")).toHaveTextContent("Stash conflicted.");
  expect(screen.queryByRole("button", { name: "Restore previous state" })).toBeNull();
});

test("right-clicking a row asks for its rewrite info and offers the rewrite items", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  vi.mocked(api.rewriteInfo).mockReset().mockResolvedValue({
    branch: "main", is_head: false, children: 2,
    edit_blocked: null, move_down_blocked: null, children_blocked: null, onto_blocked: "No way.",
  });
  render(<App />);
  await screen.findByTestId("graph-pane");
  await vi.waitFor(() => expect(lastPane().rowMenu).toBeTruthy());
  const row = { sha: "f".repeat(40), summary: "s" } as GraphRow;
  const items = await lastPane().rowMenu!(row);
  expect(api.rewriteInfo).toHaveBeenCalledWith("/r", row.sha);
  const labels = items.map((i) => i.label);
  expect(labels).toContain("Interactive rebase of the 2 children…");
  expect(labels).toContain("Edit commit message…");
  expect(items.find((i) => i.label === "Rebase main onto this commit")!.enabled).toBe(false);
  expect(labels).toContain("⚠ No way.");

  vi.mocked(api.rewriteInfo).mockRejectedValueOnce("nope");
  const failed = await lastPane().rowMenu!(row);
  expect(failed.find((i) => i.label === "Edit commit message…")!.enabled).toBe(false);
});

test("a CreateWorktree result with open_path opens it as a tab", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  vi.mocked(api.openRepoTab).mockReset().mockResolvedValue(repoTab);
  vi.mocked(api.runOp).mockReset().mockResolvedValueOnce(done({ open_path: "/wt" }));
  render(<App />);
  await screen.findByTestId("graph-pane");
  await vi.waitFor(() => expect(lastPane().rowMenu).toBeTruthy());
  const row = { sha: "f".repeat(40), summary: "s" } as GraphRow;
  vi.mocked(ask).mockReset();
  const items = await lastPane().rowMenu!(row);
  const wt = items.find((i) => i.label === "Create worktree from this commit…")!;
  wt.action!();
  await flushAll();
  // The prompt is the real modal here: fill and submit it.
  fireEvent.click(await screen.findByRole("button", { name: "Create" }));
  await flushAll();
  expect(api.openRepoTab).toHaveBeenCalledWith("/wt");
});

test("perf_diff_target_opens_and_closes", async () => {
  vi.useFakeTimers();
  try {
    const sha = "c".repeat(40);
    const file = { path: "package-lock.json", old_path: null, status: "Modified", additions: 9, deletions: 1, binary: false };
    vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
    vi.mocked(api.perfDiffTarget).mockResolvedValue([sha, "package-lock.json"]);
    vi.mocked(api.commitFiles).mockResolvedValue([{ ...file, path: "other" }, file] as never);
    vi.mocked(api.reportPerf).mockReset().mockResolvedValue(undefined);
    render(<App />);
    // The repo shows (and the timer starts) once the tabs have loaded.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(0);
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(4900);
    });
    expect(screen.queryByTestId("diff")).toBeNull();
    expect(api.commitFiles).not.toHaveBeenCalled();

    await act(async () => {
      await vi.advanceTimersByTimeAsync(200);
    });
    expect(api.commitFiles).toHaveBeenCalledWith("/r", sha, null);
    expect(screen.getByTestId("diff")).toBeInTheDocument();
    const shown = diffProps[diffProps.length - 1];
    expect(shown.initialForce).toBe(true);
    expect(shown.source).toEqual({ kind: "commit", sha, parent: null, file });
    expect(api.reportPerf).not.toHaveBeenCalled();

    await act(async () => {
      shown.onLoaded!();
      await vi.advanceTimersByTimeAsync(0);
    });
    expect(api.reportPerf).toHaveBeenCalledWith("diff_open", expect.any(Number));
    // A reload of the same diff does not report or re-arm anything.
    await act(async () => shown.onLoaded!());
    expect(api.reportPerf).toHaveBeenCalledTimes(1);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(29900);
    });
    expect(screen.getByTestId("diff")).toBeInTheDocument();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(200);
    });
    expect(screen.queryByTestId("diff")).toBeNull();
    expect(api.reportPerf).toHaveBeenLastCalledWith("diff_closed", 0);
    expect(api.reportPerf).toHaveBeenCalledTimes(2);
  } finally {
    vi.useRealTimers();
  }
});

const conflictedStatus = (operation: WorkingStatus["operation"]) =>
  wipStatus({
    conflicted: [
      { path: "a.txt", old_path: null, status: "Conflicted" },
      { path: "b.bin", old_path: null, status: "Conflicted" },
    ],
    operation,
  });
const conflictList = [
  { path: "a.txt", kind: "BothModified" as const, text: true, submodule: false },
  { path: "b.bin", kind: "BothModified" as const, text: false, submodule: false },
];

test("clicking a conflicted WIP row opens its conflict over the graph, even with no operation; closing returns", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  // A stash pop can conflict with no operation in progress.
  vi.mocked(api.workingStatus).mockResolvedValue(conflictedStatus(null));
  vi.mocked(api.conflictFiles).mockResolvedValue(conflictList);
  render(<App />);
  await screen.findByTestId("graph-pane");
  await vi.waitFor(() => expect(api.conflictFiles).toHaveBeenCalledWith("/r"));
  await flushAll();
  act(() => lastPane().wip!.onSelect());
  await screen.findByTestId("wip-panel");
  act(() => wipPanelProps[wipPanelProps.length - 1].onOpenConflict({ path: "b.bin", old_path: null, status: "Conflicted" }));
  expect(screen.getByTestId("conflict")).toBeInTheDocument();
  const last = conflictProps[conflictProps.length - 1];
  expect(last.root).toBe("/r");
  expect(last.file).toEqual(conflictList[1]);
  expect(typeof last.run).toBe("function");
  expect(screen.getByTestId("graph-pane").parentElement).toHaveClass("hidden");
  expect((lastPane() as { shortcuts?: boolean }).shortcuts).toBe(false);

  fireEvent.click(screen.getByTestId("conflict")); // onClose
  expect(screen.queryByTestId("conflict")).toBeNull();
  expect(screen.getByTestId("graph-pane").parentElement).not.toHaveClass("hidden");
});

test("the banner's Resolve… opens the first conflicted file", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  vi.mocked(api.workingStatus).mockResolvedValue(conflictedStatus({ kind: "Merge", step: null, total: null, head_name: null }));
  vi.mocked(api.conflictFiles).mockResolvedValue(conflictList);
  render(<App />);
  expect(await screen.findByText("2 conflicted files")).toBeInTheDocument();
  await vi.waitFor(() => expect(api.conflictFiles).toHaveBeenCalledWith("/r"));
  await flushAll();
  fireEvent.click(screen.getByRole("button", { name: "Resolve…" }));
  expect(screen.getByTestId("conflict")).toBeInTheDocument();
  expect(conflictProps[conflictProps.length - 1].file).toEqual(conflictList[0]);
  expect(screen.getByTestId("graph-pane").parentElement).toHaveClass("hidden");
});

const rebaseOp = { kind: "Rebase" as const, step: 1, total: 2, head_name: "main" };

/** A repo tab with a.txt and b.bin in conflict, the list loaded. */
async function withConflicts(operation: WorkingStatus["operation"] = rebaseOp, tabs: TabsView = repoTab) {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(tabs);
  vi.mocked(api.workingStatus).mockResolvedValue(conflictedStatus(operation));
  vi.mocked(api.conflictFiles).mockResolvedValue(conflictList);
  render(<App />);
  await screen.findByTestId("graph-pane");
  await vi.waitFor(() => expect(api.conflictFiles).toHaveBeenCalledWith("/r"));
  await flushAll();
  act(() => lastPane().wip!.onSelect());
  await screen.findByTestId("wip-panel");
}
const lastWip = () => wipPanelProps[wipPanelProps.length - 1];
const clickConflict = (path: string) => act(() => lastWip().onOpenConflict({ path, old_path: null, status: "Conflicted" }));

test("Continue, Skip and Abort from the banner close an open conflict view", async () => {
  await withConflicts();
  vi.mocked(api.runOp).mockReset().mockResolvedValue(done({}));
  vi.mocked(ask).mockResolvedValue(true);
  for (const name of ["Continue", "Skip…", "Abort…"]) {
    clickConflict("a.txt");
    expect(screen.getByTestId("conflict")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name }));
    await flushAll();
    await flushAll();
    expect(screen.queryByTestId("conflict"), name).toBeNull();
  }
  expect(vi.mocked(api.runOp).mock.calls.map((c) => (c[2] as { kind: string }).kind)).toEqual(["Continue", "Skip", "Abort"]);
});

test("a refused Continue keeps the conflict view open; a successful one closes it", async () => {
  await withConflicts();
  vi.mocked(api.runOp).mockReset().mockRejectedValueOnce("Continue refused");
  clickConflict("a.txt");
  fireEvent.click(screen.getByRole("button", { name: "Continue" }));
  await flushAll();
  await flushAll();
  expect(api.runOp).toHaveBeenCalledTimes(1);
  expect(screen.getByTestId("conflict")).toBeInTheDocument();

  vi.mocked(api.runOp).mockResolvedValueOnce(done({}));
  fireEvent.click(screen.getByRole("button", { name: "Continue" }));
  await flushAll();
  await flushAll();
  expect(api.runOp).toHaveBeenCalledTimes(2);
  expect(screen.queryByTestId("conflict")).toBeNull();
});

test("a failed conflict list load does not leave clicks saying it is still loading", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  vi.mocked(api.workingStatus).mockResolvedValue(conflictedStatus(null));
  vi.mocked(api.conflictFiles).mockRejectedValue("list boom");
  render(<App />);
  await screen.findByTestId("graph-pane");
  await vi.waitFor(() => expect(api.conflictFiles).toHaveBeenCalledWith("/r"));
  await flushAll();
  act(() => lastPane().wip!.onSelect());
  await screen.findByTestId("wip-panel");
  clickConflict("a.txt");
  expect(screen.queryByText("Conflict list is still loading.")).toBeNull();
  expect(screen.queryByTestId("conflict")).toBeNull();
});

test("a reload that no longer lists the open file closes its conflict view", async () => {
  await withConflicts(null);
  clickConflict("b.bin");
  await vi.waitFor(() => expect(listeners["repo-changed"]).toBeDefined());
  const changed = () => act(async () => listeners["repo-changed"]({ payload: { root: "/r", generation: 1, refs: false, worktree: true } }));

  // Still listed: stays open.
  await changed();
  await flushAll();
  expect(screen.getByTestId("conflict")).toBeInTheDocument();

  vi.mocked(api.conflictFiles).mockResolvedValue([conflictList[0]]);
  await changed();
  await flushAll();
  expect(screen.queryByTestId("conflict")).toBeNull();
});

test("a reload that lists no conflicts at all closes the conflict view", async () => {
  await withConflicts(null);
  clickConflict("b.bin");
  await vi.waitFor(() => expect(listeners["repo-changed"]).toBeDefined());
  vi.mocked(api.workingStatus).mockResolvedValue(wipStatus());
  await act(async () => listeners["repo-changed"]({ payload: { root: "/r", generation: 1, refs: false, worktree: true } }));
  await flushAll();
  expect(screen.queryByTestId("conflict")).toBeNull();
});

test("clicking the open conflict's file again remounts its view, so it reloads", async () => {
  await withConflicts(null);
  conflictMounts.length = 0;
  clickConflict("a.txt");
  clickConflict("a.txt");
  expect(conflictMounts).toEqual(["a.txt", "a.txt"]);
  expect(screen.getAllByTestId("conflict")).toHaveLength(1);
});

test("clicking a file missing from the conflict list toasts why", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  vi.mocked(api.workingStatus).mockResolvedValue(conflictedStatus(null));
  const list = deferred<typeof conflictList>();
  vi.mocked(api.conflictFiles).mockReturnValue(list.promise);
  render(<App />);
  await screen.findByTestId("graph-pane");
  await vi.waitFor(() => expect(api.conflictFiles).toHaveBeenCalledWith("/r"));
  act(() => lastPane().wip!.onSelect());
  await screen.findByTestId("wip-panel");

  clickConflict("a.txt");
  expect(screen.getByRole("status")).toHaveTextContent("Conflict list is still loading.");
  expect(screen.queryByTestId("conflict")).toBeNull();

  await act(async () => list.resolve([conflictList[0]]));
  clickConflict("b.bin");
  expect(screen.getByRole("status")).toHaveTextContent("That file is no longer in conflict.");
  expect(screen.queryByTestId("conflict")).toBeNull();
});

test("changing repo clears an open conflict view", async () => {
  const twoTabs: TabsView = {
    tabs: [
      repoTab.tabs[0],
      { path: "/s", repo: { root: "/s", git_dir: "/s/.git", name: "s", head: { kind: "Branch", name: "main" } }, error: null },
    ],
    active: 0,
  };
  await withConflicts(null, twoTabs);
  clickConflict("a.txt");
  expect(screen.getByTestId("conflict")).toBeInTheDocument();
  vi.mocked(api.setActiveTab).mockResolvedValueOnce({ ...twoTabs, active: 1 });
  fireEvent.click(screen.getByRole("tab", { name: /^s/ }));
  await flushAll();
  await vi.waitFor(() => expect(lastPane().root).toBe("/s"));
  expect(screen.queryByTestId("conflict")).toBeNull();
});

test("opening a diff replaces an open conflict view; closing the diff does not bring it back", async () => {
  await withConflicts(null);
  clickConflict("a.txt");
  act(() => lastWip().onOpenFile({ path: "a.txt", old_path: null, status: "Conflicted" }, false));
  expect(screen.getByTestId("diff")).toBeInTheDocument();
  expect(screen.queryByTestId("conflict")).toBeNull();
  fireEvent.click(screen.getByTestId("diff")); // onClose
  expect(screen.queryByTestId("conflict")).toBeNull();
  expect(screen.getByTestId("graph-pane").parentElement).not.toHaveClass("hidden");
});

test("Esc closes the open diff, but not while typing in a text field", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  render(<App />);
  await screen.findByTestId("graph-pane");
  act(() => lastPane().wip!.onSelect());
  await screen.findByTestId("wip-panel");
  act(() => wipPanelProps[wipPanelProps.length - 1].onOpenFile({ path: "x", old_path: null, status: "Modified" }, false));
  expect(screen.getByTestId("diff")).toBeInTheDocument();
  const input = document.createElement("input");
  document.body.appendChild(input);
  fireEvent.keyDown(input, { key: "Escape" });
  expect(screen.getByTestId("diff")).toBeInTheDocument();
  input.remove();
  // A focused checkbox (the diff's Ignore whitespace) takes no text: Esc still closes.
  const box = document.createElement("input");
  box.type = "checkbox";
  document.body.appendChild(box);
  fireEvent.keyDown(box, { key: "Escape" });
  box.remove();
  expect(screen.queryByTestId("diff")).toBeNull();
  expect(screen.getByTestId("graph-pane").parentElement).not.toHaveClass("hidden");
});

test("Esc closes the open conflict view", async () => {
  await withConflicts(null);
  clickConflict("a.txt");
  expect(screen.getByTestId("conflict")).toBeInTheDocument();
  fireEvent.keyDown(document.body, { key: "Escape" });
  expect(screen.queryByTestId("conflict")).toBeNull();
  expect(screen.getByTestId("graph-pane").parentElement).not.toHaveClass("hidden");
});

test("⌘/ opens the shortcut overlay; Esc closes it before any view", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  render(<App />);
  await screen.findByTestId("graph-pane");
  act(() => lastPane().wip!.onSelect());
  await screen.findByTestId("wip-panel");
  act(() => wipPanelProps[wipPanelProps.length - 1].onOpenFile({ path: "x", old_path: null, status: "Modified" }, false));
  fireEvent.keyDown(document.body, { key: "/", metaKey: true });
  expect(screen.getByRole("dialog", { name: "Keyboard shortcuts" })).toBeInTheDocument();
  fireEvent.keyDown(document.body, { key: "Escape" });
  expect(screen.queryByRole("dialog", { name: "Keyboard shortcuts" })).toBeNull();
  expect(screen.getByTestId("diff")).toBeInTheDocument();
  fireEvent.keyDown(document.body, { key: "/", metaKey: true });
  fireEvent.keyDown(document.body, { key: "/", metaKey: true });
  expect(screen.queryByRole("dialog", { name: "Keyboard shortcuts" })).toBeNull();
});

test("⌘W closes the active tab and ⌘R reloads it", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  vi.mocked(api.refreshTab).mockReset().mockResolvedValue(repoTab);
  vi.mocked(api.closeTab).mockReset().mockResolvedValue({ tabs: [], active: null });
  render(<App />);
  await screen.findByTestId("graph-pane");
  fireEvent.keyDown(document.body, { key: "r", metaKey: true });
  expect(api.refreshTab).toHaveBeenCalledWith("/r");
  fireEvent.keyDown(document.body, { key: "w", metaKey: true });
  expect(api.closeTab).toHaveBeenCalledWith("/r");
  expect(await screen.findByText("Open a repository with +")).toBeInTheDocument();
});

test("toolbar shortcuts run fetch, pull (repo default) and push", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  vi.mocked(api.runOp).mockReset().mockResolvedValue({ message: null, restore: null, open_path: null, skipped: false });
  render(<App />);
  await screen.findByTestId("graph-pane");
  await flushAll();
  vi.mocked(api.runOp).mockClear();
  fireEvent.keyDown(document.body, { key: "F", metaKey: true, shiftKey: true });
  await flushAll();
  fireEvent.keyDown(document.body, { key: "L", metaKey: true, shiftKey: true });
  await flushAll();
  fireEvent.keyDown(document.body, { key: "P", metaKey: true, shiftKey: true });
  await flushAll();
  const kinds = vi.mocked(api.runOp).mock.calls.map((c) => c[2] as { kind: string; mode?: string; force?: boolean; background?: boolean });
  expect(kinds).toEqual([
    expect.objectContaining({ kind: "Fetch", background: false }),
    expect.objectContaining({ kind: "Pull", mode: "Default" }),
    expect.objectContaining({ kind: "Push", force: false }),
  ]);
});

test("each tab has its own op queue, panel and busy toolbar; closing a tab cancels its op and drops its restore point", async () => {
  const sTab = { path: "/s", repo: { root: "/s", git_dir: "/s/.git", name: "s", head: { kind: "Branch" as const, name: "main" } }, error: null };
  const both: TabsView = { tabs: [repoTab.tabs[0], sTab], active: 0 };
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(both);
  vi.mocked(api.workingStatus).mockResolvedValue(wipStatus({ head: "after1" }));
  vi.mocked(api.opCancel).mockReset().mockResolvedValue(true);
  const point = { label: "Reset main", before: "before1", after: "after1", branch: "refs/heads/main", mode: "Mixed" as const };
  let finishPush!: (e: unknown) => void;
  vi.mocked(api.runOp)
    .mockReset()
    .mockResolvedValueOnce(done({ restore: point }))
    .mockReturnValueOnce(new Promise((_, rej) => (finishPush = rej)));
  render(<App />);
  await screen.findByTestId("graph-pane");
  await vi.waitFor(() => expect(lastPane().wip).toBeTruthy());
  const row = { sha: "f".repeat(40), summary: "s" } as GraphRow;

  // A restore point on /r, then a push that keeps running there.
  fireEvent.click(screen.getByRole("button", { name: "Pull" }));
  await flushAll();
  await flushAll();
  expect((await lastPane().rowMenu!(row)).map((i) => i.label)).toContain("Restore previous state (Reset main)");
  fireEvent.click(screen.getByRole("button", { name: "Push" }));
  await flushAll();
  const pushId = vi.mocked(api.runOp).mock.calls[1][1];
  expect(screen.getByRole("region", { name: "Operation output" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Fetch" })).toBeDisabled();

  // On /s: its own idle queue, no panel.
  vi.mocked(api.setActiveTab).mockResolvedValueOnce({ ...both, active: 1 });
  fireEvent.click(screen.getByRole("tab", { name: /^s/ }));
  await flushAll();
  await vi.waitFor(() => expect(lastPane().root).toBe("/s"));
  expect(screen.queryByRole("region", { name: "Operation output" })).toBeNull();
  expect(screen.getByRole("button", { name: "Fetch" })).toBeEnabled();

  // Closing /r cancels its push (after asking); /s is left alone.
  vi.mocked(ask).mockResolvedValueOnce(true);
  vi.mocked(api.closeTab).mockReset().mockResolvedValueOnce({ tabs: [sTab], active: 0 });
  fireEvent.click(screen.getByRole("button", { name: "Close r" }));
  await flushAll();
  expect(api.closeTab).toHaveBeenCalledWith("/r");
  expect(api.opCancel).toHaveBeenCalledTimes(1);
  expect(api.opCancel).toHaveBeenCalledWith(pushId);
  await act(async () => finishPush("Cancelled"));
  expect(screen.queryByRole("alert")).toBeNull();

  // Reopened, /r has no restore point and an idle toolbar.
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(both);
  await vi.waitFor(() => expect(listeners["tabs-changed"]).toBeDefined());
  await act(async () => listeners["tabs-changed"]());
  await vi.waitFor(() => expect(lastPane().root).toBe("/r"));
  expect((await lastPane().rowMenu!(row)).map((i) => i.label)).not.toContain("Restore previous state (Reset main)");
  expect(screen.getByRole("button", { name: "Fetch" })).toBeEnabled();
});

test("restored_toast_says_restored", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  vi.mocked(api.workingStatus).mockResolvedValue(wipStatus({ head: "after1" }));
  const point = { label: "Reset main", before: "before1", after: "after1", branch: "refs/heads/main", mode: "Mixed" as const };
  vi.mocked(api.runOp).mockReset().mockResolvedValueOnce(done({ restore: point }));
  render(<App />);
  await screen.findByTestId("graph-pane");
  await vi.waitFor(() => expect(lastPane().wip).toBeTruthy());
  fireEvent.click(screen.getByRole("button", { name: "Pull" }));
  await flushAll();
  await flushAll();
  vi.mocked(api.runOp).mockResolvedValueOnce(done({ message: "Restored main to before1." }));
  fireEvent.click(screen.getByRole("button", { name: "Restore previous state" }));
  await flushAll();
  await flushAll();
  expect(screen.getByRole("status")).toHaveTextContent("Restored main to before1.");
});

test("banner_result_toasts", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  vi.mocked(api.workingStatus).mockResolvedValue(
    wipStatus({ operation: { kind: "Rebase", step: 1, total: 2, head_name: "main" } }),
  );
  vi.mocked(ask).mockResolvedValue(true);
  render(<App />);
  await screen.findByRole("button", { name: "Continue" });
  for (const [name, msg] of [["Continue", "Continued."], ["Skip…", "Skipped."], ["Abort…", "Aborted."]]) {
    vi.mocked(api.runOp).mockReset().mockResolvedValueOnce(done({ message: msg }));
    fireEvent.click(screen.getByRole("button", { name }));
    await flushAll();
    await flushAll();
    expect(screen.getByRole("status"), name).toHaveTextContent(msg);
  }
});

test("close_tab_prunes_restore_point", async () => {
  const sTab = { path: "/s", repo: { root: "/s", git_dir: "/s/.git", name: "s", head: { kind: "Branch" as const, name: "main" } }, error: null };
  const both: TabsView = { tabs: [repoTab.tabs[0], sTab], active: 0 };
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(both);
  vi.mocked(api.workingStatus).mockResolvedValue(wipStatus({ head: "after1" }));
  const point = { label: "Reset main", before: "before1", after: "after1", branch: "refs/heads/main", mode: "Mixed" as const };
  vi.mocked(api.runOp).mockReset().mockResolvedValueOnce(done({ restore: point }));
  render(<App />);
  await screen.findByTestId("graph-pane");
  await vi.waitFor(() => expect(lastPane().wip).toBeTruthy());
  const row = { sha: "f".repeat(40), summary: "s" } as GraphRow;
  fireEvent.click(screen.getByRole("button", { name: "Pull" }));
  await flushAll();
  await flushAll();
  expect((await lastPane().rowMenu!(row)).map((i) => i.label)).toContain("Restore previous state (Reset main)");
  vi.mocked(api.closeTab).mockReset().mockResolvedValueOnce({ tabs: [sTab], active: 0 });
  fireEvent.click(screen.getByRole("button", { name: "Close r" }));
  await flushAll();
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(both);
  await vi.waitFor(() => expect(listeners["tabs-changed"]).toBeDefined());
  await act(async () => listeners["tabs-changed"]());
  await vi.waitFor(() => expect(lastPane().root).toBe("/r"));
  expect((await lastPane().rowMenu!(row)).map((i) => i.label)).not.toContain("Restore previous state (Reset main)");
});

const sTab = { path: "/s", repo: { root: "/s", git_dir: "/s/.git", name: "s", head: { kind: "Branch" as const, name: "main" } }, error: null };
const rAndS: TabsView = { tabs: [repoTab.tabs[0], sTab], active: 0 };
const resetPoint = { label: "reset to before1", before: "before1", after: "after1", branch: "refs/heads/main", mode: "Mixed" as const };
const fRow = { sha: "f".repeat(40), summary: "s" } as GraphRow;
const restoreItem = "Restore previous state (reset to before1)";

test("⌘ shortcuts other than help stop at an open dialog", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  vi.mocked(api.closeTab).mockReset().mockResolvedValue({ tabs: [], active: null });
  render(<App />);
  await screen.findByTestId("graph-pane");
  await flushAll();
  fireEvent.keyDown(document.body, { key: "b", metaKey: true });
  const dialog = await screen.findByRole("dialog", { name: "Create branch" });
  // ⌘W from the dialog's field and from outside it: the tab stays.
  fireEvent.keyDown(document.activeElement!, { key: "w", metaKey: true });
  fireEvent.keyDown(document.body, { key: "w", metaKey: true });
  expect(api.closeTab).not.toHaveBeenCalled();
  // ⌘B again does not stack a second prompt.
  fireEvent.keyDown(document.body, { key: "b", metaKey: true });
  await flushAll();
  expect(screen.getAllByRole("dialog")).toEqual([dialog]);
  // ⌘/ still opens the shortcut list.
  fireEvent.keyDown(document.body, { key: "/", metaKey: true });
  expect(screen.getByRole("dialog", { name: "Keyboard shortcuts" })).toBeInTheDocument();
});

test("closing a tab whose repo has a running op asks first; declining keeps the tab and the op", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  vi.mocked(api.opCancel).mockReset().mockResolvedValue(true);
  vi.mocked(api.closeTab).mockReset().mockResolvedValue({ tabs: [], active: null });
  vi.mocked(api.runOp).mockReset().mockReturnValueOnce(new Promise(() => {}));
  vi.mocked(ask).mockReset().mockResolvedValue(false);
  vi.mocked(showContextMenu).mockReset().mockResolvedValue(undefined);
  render(<App />);
  await screen.findByTestId("graph-pane");
  await flushAll();
  fireEvent.click(screen.getByRole("button", { name: "Push" }));
  await flushAll();
  const question = ["Close this tab? The running push will be cancelled.", expect.objectContaining({ okLabel: "Close tab" })];

  fireEvent.keyDown(document.body, { key: "w", metaKey: true });
  await flushAll();
  expect(ask).toHaveBeenCalledWith(...question);
  fireEvent.click(screen.getByRole("button", { name: "Close r" }));
  await flushAll();
  fireEvent.contextMenu(screen.getByRole("tab", { name: /^r/ }));
  await flushAll();
  const menuCalls = vi.mocked(showContextMenu).mock.calls;
  const items = menuCalls[menuCalls.length - 1][0];
  act(() => items.find((i) => i.label === "Close tab")!.action!());
  await flushAll();
  expect(ask).toHaveBeenCalledTimes(3);
  expect(api.closeTab).not.toHaveBeenCalled();
  expect(api.opCancel).not.toHaveBeenCalled();
  expect(screen.getByRole("region", { name: "Operation output" })).toBeInTheDocument();

  vi.mocked(ask).mockResolvedValueOnce(true);
  fireEvent.keyDown(document.body, { key: "w", metaKey: true });
  await flushAll();
  expect(api.closeTab).toHaveBeenCalledWith("/r");
  expect(api.opCancel).toHaveBeenCalledTimes(1);
});

test("a cancel after HEAD moved toasts that the change was made, with Restore", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  vi.mocked(api.workingStatus).mockResolvedValue(wipStatus({ head: "after1" }));
  vi.mocked(api.runOp).mockReset().mockRejectedValueOnce({ message: "Cancelled", restore: resetPoint });
  render(<App />);
  await screen.findByTestId("graph-pane");
  await vi.waitFor(() => expect(lastPane().wip).toBeTruthy());
  fireEvent.click(screen.getByRole("button", { name: "Pull" }));
  await flushAll();
  await flushAll();
  expect(screen.getByRole("status")).toHaveTextContent("Cancelled, but the reset to before1 was already made.");
  vi.mocked(api.runOp).mockResolvedValueOnce(done({}));
  fireEvent.click(screen.getByRole("button", { name: "Restore previous state" }));
  await flushAll();
  expect(api.runOp).toHaveBeenLastCalledWith("/r", expect.any(Number), { kind: "Restore", point: resetPoint });
});

test("an op's toast names its repo when another tab is active; its error waits in that repo's banner", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(rAndS);
  vi.mocked(api.workingStatus).mockResolvedValue(wipStatus({ upstream: "origin/main" }));
  let failPull!: (e: unknown) => void;
  let rejectPush!: (e: unknown) => void;
  vi.mocked(api.runOp)
    .mockReset()
    .mockReturnValueOnce(new Promise((_, rej) => (failPull = rej)))
    .mockReturnValueOnce(new Promise((_, rej) => (rejectPush = rej)));
  render(<App />);
  await screen.findByTestId("graph-pane");
  await flushAll();
  fireEvent.click(screen.getByRole("button", { name: "Pull" }));
  await flushAll();
  vi.mocked(api.setActiveTab).mockResolvedValueOnce({ ...rAndS, active: 1 });
  fireEvent.click(screen.getByRole("tab", { name: /^s/ }));
  await flushAll();
  await vi.waitFor(() => expect(lastPane().root).toBe("/s"));
  await act(async () => failPull("fatal: no upstream"));
  // /s is active: no banner, a toast names the failing repo.
  expect(document.querySelector(".banner")).toBeNull();
  expect(screen.getByRole("status")).toHaveTextContent("r: fatal: no upstream");

  // Back on /r its banner shows the error as git said it, with no prefix.
  vi.mocked(api.setActiveTab).mockResolvedValueOnce(rAndS);
  fireEvent.click(screen.getByRole("tab", { name: /^r/ }));
  await vi.waitFor(() => expect(lastPane().root).toBe("/r"));
  await flushAll();
  expect(document.querySelector(".banner")).toHaveTextContent(/^fatal: no upstream/);
  // A push is rejected after switching to /s again: the toast names r.
  fireEvent.click(screen.getByRole("button", { name: "Push" }));
  await flushAll();
  vi.mocked(api.setActiveTab).mockResolvedValueOnce({ ...rAndS, active: 1 });
  fireEvent.click(screen.getByRole("tab", { name: /^s/ }));
  await vi.waitFor(() => expect(lastPane().root).toBe("/s"));
  await act(async () => rejectPush(" ! [rejected]        main -> main (non-fast-forward)"));
  await flushAll();
  expect(screen.getByRole("status")).toHaveTextContent("r: Push was rejected.");
});

test("a late success after its tab closed stores no restore point and toasts nothing", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(rAndS);
  vi.mocked(api.workingStatus).mockResolvedValue(wipStatus({ head: "after1" }));
  vi.mocked(api.opCancel).mockReset().mockResolvedValue(true);
  vi.mocked(ask).mockReset().mockResolvedValue(true);
  let finish!: (v: unknown) => void;
  vi.mocked(api.runOp).mockReset().mockReturnValueOnce(new Promise((res) => (finish = res)) as never);
  render(<App />);
  await screen.findByTestId("graph-pane");
  await vi.waitFor(() => expect(lastPane().wip).toBeTruthy());
  fireEvent.click(screen.getByRole("button", { name: "Pull" }));
  await flushAll();
  vi.mocked(api.closeTab).mockReset().mockResolvedValueOnce({ tabs: [sTab], active: 0 });
  fireEvent.click(screen.getByRole("button", { name: "Close r" }));
  await flushAll();
  expect(api.opCancel).toHaveBeenCalledTimes(1);
  // The cancel came too late: the op still succeeded, with a restore point.
  await act(async () => finish(done({ restore: resetPoint })));
  await flushAll();
  expect(screen.queryByRole("status")).toBeNull();
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(rAndS);
  await vi.waitFor(() => expect(listeners["tabs-changed"]).toBeDefined());
  await act(async () => listeners["tabs-changed"]());
  await vi.waitFor(() => expect(lastPane().root).toBe("/r"));
  expect((await lastPane().rowMenu!(fRow)).map((i) => i.label)).not.toContain(restoreItem);
});

test("closing one of two tabs on the same repo keeps its running op and restore point", async () => {
  const twin = { ...repoTab.tabs[0], path: "/r/sub" };
  const twins: TabsView = { tabs: [repoTab.tabs[0], twin], active: 0 };
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(twins);
  vi.mocked(api.workingStatus).mockResolvedValue(wipStatus({ head: "after1" }));
  vi.mocked(api.opCancel).mockReset().mockResolvedValue(true);
  vi.mocked(ask).mockReset().mockResolvedValue(false);
  vi.mocked(api.runOp)
    .mockReset()
    .mockResolvedValueOnce(done({ restore: resetPoint }))
    .mockReturnValueOnce(new Promise(() => {}));
  render(<App />);
  await screen.findByTestId("graph-pane");
  await vi.waitFor(() => expect(lastPane().wip).toBeTruthy());
  fireEvent.click(screen.getByRole("button", { name: "Pull" }));
  await flushAll();
  await flushAll();
  fireEvent.click(screen.getByRole("button", { name: "Push" }));
  await flushAll();
  vi.mocked(api.closeTab).mockReset().mockResolvedValueOnce({ tabs: [twin], active: 0 });
  fireEvent.click(screen.getAllByRole("button", { name: "Close r" })[0]);
  await flushAll();
  // Not the last tab on /r: nothing is cancelled, so there is nothing to ask.
  expect(ask).not.toHaveBeenCalled();
  expect(api.closeTab).toHaveBeenCalledWith("/r");
  expect(api.opCancel).not.toHaveBeenCalled();
  expect(screen.getByRole("region", { name: "Operation output" })).toBeInTheDocument();
  expect((await lastPane().rowMenu!(fRow)).map((i) => i.label)).toContain(restoreItem);
});

// Error banners belong to their repo: a failure shows only while its repo's tab is active.
// The streamed op panel has its own alert; the banner is the one under the tab bar.
const banner = () => document.querySelector<HTMLElement>(".banner");
const withTwoRepos = async (active: 0 | 1) => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce({ ...rAndS, active });
  vi.mocked(api.workingStatus).mockResolvedValue(wipStatus({ upstream: "origin/main" }));
  vi.mocked(api.opCancel).mockReset().mockResolvedValue(true);
  vi.mocked(ask).mockReset().mockResolvedValue(true);
  render(<App />);
  await screen.findByTestId("graph-pane");
  await vi.waitFor(() => expect(lastPane().root).toBe(active === 0 ? "/r" : "/s"));
  await flushAll();
};
const failableOps = () => {
  const fails: ((e: unknown) => void)[] = [];
  vi.mocked(api.runOp)
    .mockReset()
    .mockImplementation(() => new Promise((_, rej) => fails.push(rej)) as never);
  return fails;
};
const pull = async () => {
  fireEvent.click(screen.getByRole("button", { name: "Pull" }));
  await flushAll();
};
const switchTo = async (index: 0 | 1) => {
  vi.mocked(api.setActiveTab).mockResolvedValueOnce({ ...rAndS, active: index });
  fireEvent.click(screen.getByRole("tab", { name: index === 0 ? /^r/ : /^s/ }));
  await vi.waitFor(() => expect(lastPane().root).toBe(index === 0 ? "/r" : "/s"));
  await flushAll();
};

test("an op error is shown only while its repo is active", async () => {
  await withTwoRepos(0);
  const fails = failableOps();
  await pull();
  await act(async () => fails[0]("fatal: boom r"));
  expect(banner()!).toHaveTextContent("fatal: boom r");
  // Active repo: the banner is enough, no extra toast.
  expect(screen.queryByRole("status")).toBeNull();

  await switchTo(1);
  expect(banner()).toBeNull();
  await switchTo(0);
  expect(banner()!).toHaveTextContent("fatal: boom r");
  expect(banner()!).not.toHaveTextContent("r: fatal");
});

test("an op error of a background repo toasts its name and waits for its tab", async () => {
  await withTwoRepos(1);
  const fails = failableOps();
  await pull(); // on /s
  await switchTo(0);
  await act(async () => fails[0]("fatal: boom s"));
  expect(banner()).toBeNull();
  expect(screen.getByRole("status")).toHaveTextContent("s: fatal: boom s");

  await switchTo(1);
  expect(banner()!).toHaveTextContent("fatal: boom s");
});

test("Dismiss clears only the shown repo's error", async () => {
  await withTwoRepos(1);
  const fails = failableOps();
  await pull(); // on /s
  await switchTo(0);
  await pull(); // on /r
  await act(async () => fails[0]("fatal: boom s"));
  await act(async () => fails[1]("fatal: boom r"));
  expect(banner()!).toHaveTextContent("fatal: boom r");

  fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
  expect(banner()).toBeNull();
  await switchTo(1);
  expect(banner()!).toHaveTextContent("fatal: boom s");
});

test("a non-cancel op error that arrives after its tab closed is dropped", async () => {
  await withTwoRepos(0);
  const fails = failableOps();
  await pull();
  vi.mocked(api.closeTab).mockReset().mockResolvedValueOnce({ tabs: [sTab], active: 0 });
  fireEvent.click(screen.getByRole("button", { name: "Close r" }));
  await flushAll();
  expect(api.opCancel).toHaveBeenCalledTimes(1);
  await act(async () => fails[0]("fatal: late failure"));
  await flushAll();
  expect(banner()).toBeNull();
  expect(screen.queryByRole("status")).toBeNull();
});

test("closing a tab drops its error: reopening it shows no stale banner", async () => {
  await withTwoRepos(0);
  const fails = failableOps();
  await pull();
  await act(async () => fails[0]("fatal: boom r"));
  expect(banner()!).toHaveTextContent("fatal: boom r");

  vi.mocked(api.closeTab).mockReset().mockResolvedValueOnce({ tabs: [sTab], active: 0 });
  fireEvent.click(screen.getByRole("button", { name: "Close r" }));
  await flushAll();
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(rAndS);
  await vi.waitFor(() => expect(listeners["tabs-changed"]).toBeDefined());
  await act(async () => listeners["tabs-changed"]());
  await vi.waitFor(() => expect(lastPane().root).toBe("/r"));
  expect(banner()).toBeNull();
});

// File view: opened from the file menus, replaces the graph, closes after the diff.
const fileCommit = (c: string, over: Record<string, unknown> = {}) => ({
  sha: c.repeat(40), summary: `subject ${c}`, author: "Ada", time: 1_700_000_000, path: "src/a.ts", status: "M", old_path: null, ...over,
});
async function withFileView(state: FileViewState = { path: "src/a.ts", rev: "a".repeat(40), mode: "history" }, tabs: TabsView = repoTab) {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(tabs);
  vi.mocked(showContextMenu).mockResolvedValue(undefined);
  vi.mocked(api.fileHistory).mockReset().mockResolvedValue({ commits: [fileCommit("1"), fileCommit("2")], more: false });
  vi.mocked(api.fileBlame).mockReset().mockResolvedValue({ chunks: [], lines: [], too_large: false, binary: false });
  render(<App />);
  await screen.findByTestId("graph-pane");
  act(() => lastPane().onSelect("a".repeat(40)));
  act(() => detailsProps[detailsProps.length - 1].onFileView!(state));
}

test("File history from the commit file menu shows the file view and hides the graph", async () => {
  await withFileView();
  expect(await screen.findByText("subject 1")).toBeInTheDocument();
  expect(api.fileHistory).toHaveBeenCalledWith("/r", "src/a.ts", "a".repeat(40), 0);
  expect(screen.getByText("src/a.ts")).toBeInTheDocument();
  expect(screen.getByTestId("graph-pane").parentElement).toHaveClass("hidden");
  expect((lastPane() as { shortcuts?: boolean }).shortcuts).toBe(false);
});

test("the working copy's File history asks for rev null", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  vi.mocked(api.fileHistory).mockReset().mockResolvedValue({ commits: [], more: false });
  render(<App />);
  await screen.findByTestId("graph-pane");
  act(() => lastPane().wip!.onSelect());
  await screen.findByTestId("wip-panel");
  act(() => wipPanelProps[wipPanelProps.length - 1].onFileView!({ path: "x.ts", rev: null, mode: "history" }));
  expect(await screen.findByText("No history for this file.")).toBeInTheDocument();
  expect(api.fileHistory).toHaveBeenCalledWith("/r", "x.ts", null, 0);
});

test("the Close button closes the file view", async () => {
  await withFileView();
  fireEvent.click(await screen.findByRole("button", { name: "Close file view" }));
  expect(screen.queryByRole("button", { name: "Close file view" })).toBeNull();
  expect(screen.getByTestId("graph-pane").parentElement).not.toHaveClass("hidden");
});

test("clicking a history row opens that commit's diff of the path; Esc closes the diff first, then the file view", async () => {
  await withFileView();
  const file: FileChange = { path: "src/a.ts", old_path: null, status: "Modified", additions: 1, deletions: 0, binary: false };
  vi.mocked(api.commitFiles).mockResolvedValue([{ ...file, path: "other.ts" }, file]);
  fireEvent.click(await screen.findByText("subject 2"));
  expect(await screen.findByTestId("diff")).toBeInTheDocument();
  expect(api.commitFiles).toHaveBeenCalledWith("/r", "2".repeat(40), null);
  expect(diffProps[diffProps.length - 1].source).toEqual({ kind: "commit", sha: "2".repeat(40), parent: null, file });
  // The file view stays under the diff.
  fireEvent.keyDown(document.body, { key: "Escape" });
  expect(screen.queryByTestId("diff")).toBeNull();
  expect(screen.getByText("subject 2")).toBeInTheDocument();
  expect(screen.getByTestId("graph-pane").parentElement).toHaveClass("hidden");
  fireEvent.keyDown(document.body, { key: "Escape" });
  expect(screen.queryByText("subject 2")).toBeNull();
  expect(screen.getByTestId("graph-pane").parentElement).not.toHaveClass("hidden");
});

test("a commit that does not list the file says so and opens no diff", async () => {
  await withFileView();
  vi.mocked(api.commitFiles).mockResolvedValue([{ path: "other.ts", old_path: null, status: "Modified", additions: 0, deletions: 0, binary: false } satisfies FileChange]);
  fireEvent.click(await screen.findByText("subject 1"));
  expect(await screen.findByRole("status")).toHaveTextContent("That commit does not change this file in its first-parent diff.");
  expect(screen.queryByTestId("diff")).toBeNull();
  expect(screen.getByText("subject 1")).toBeInTheDocument();
});

test("a failed commitFiles toasts the error", async () => {
  await withFileView();
  vi.mocked(api.commitFiles).mockRejectedValue("bad object");
  fireEvent.click(await screen.findByText("subject 1"));
  expect(await screen.findByRole("status")).toHaveTextContent("bad object");
  expect(screen.queryByTestId("diff")).toBeNull();
});

test("Show in graph selects the commit, jumps to it and clears the file view", async () => {
  await withFileView();
  fireEvent.contextMenu(await screen.findByText("subject 2"));
  await vi.waitFor(() => expect(showContextMenu).toHaveBeenCalled());
  const items = vi.mocked(showContextMenu).mock.calls[vi.mocked(showContextMenu).mock.calls.length - 1][0];
  act(() => items.find((i) => i.label === "Show in graph")!.action!());
  expect(screen.queryByText("subject 2")).toBeNull();
  expect(detailsProps[detailsProps.length - 1].sha).toBe("2".repeat(40));
  expect(lastPane().jumpTo?.sha).toBe("2".repeat(40));
  expect(screen.getByTestId("graph-pane").parentElement).not.toHaveClass("hidden");
});

test("Blame at this commit switches the view to blame with the row's path and commit", async () => {
  await withFileView();
    fireEvent.contextMenu(await screen.findByText("subject 2"));
  await vi.waitFor(() => expect(showContextMenu).toHaveBeenCalled());
  const items = vi.mocked(showContextMenu).mock.calls[vi.mocked(showContextMenu).mock.calls.length - 1][0];
  act(() => items.find((i) => i.label === "Blame at this commit")!.action!());
  expect(await screen.findByText("This file is empty.")).toBeInTheDocument();
  expect(api.fileBlame).toHaveBeenCalledWith("/r", "src/a.ts", "2".repeat(40));
  expect(screen.getByText(/2222222/)).toBeInTheDocument();
});

test("the History | Blame switch changes the mode", async () => {
  await withFileView();
  await screen.findByText("subject 1");
  fireEvent.click(screen.getByRole("button", { name: "Blame" }));
  expect(await screen.findByText("This file is empty.")).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "History" }));
  expect(await screen.findByText("subject 1")).toBeInTheDocument();
});

test("selecting another commit keeps the file view; changing repo clears it", async () => {
  const twoTabs: TabsView = {
    tabs: [
      repoTab.tabs[0],
      { path: "/s", repo: { root: "/s", git_dir: "/s/.git", name: "s", head: { kind: "Branch", name: "main" } }, error: null },
    ],
    active: 0,
  };
  await withFileView(undefined, twoTabs);
  await screen.findByText("subject 1");
  act(() => lastPane().onSelect("b".repeat(40)));
  expect(screen.getByText("subject 1")).toBeInTheDocument();
  vi.mocked(api.setActiveTab).mockResolvedValueOnce({ ...twoTabs, active: 1 });
  fireEvent.click(screen.getByRole("tab", { name: /^s/ }));
  await flushAll();
  await vi.waitFor(() => expect(lastPane().root).toBe("/s"));
  expect(screen.queryByText("subject 1")).toBeNull();
  expect(screen.queryByRole("button", { name: "Close file view" })).toBeNull();
});

test("opening a conflict replaces an open file view", async () => {
  await withConflicts(null);
  vi.mocked(api.fileHistory).mockReset().mockResolvedValue({ commits: [fileCommit("1")], more: false });
  act(() => lastWip().onFileView!({ path: "a.txt", rev: null, mode: "history" }));
  expect(await screen.findByText("subject 1")).toBeInTheDocument();
  clickConflict("a.txt");
  expect(screen.getByTestId("conflict")).toBeInTheDocument();
  expect(screen.queryByText("subject 1")).toBeNull();
});

test("a commitFiles answer that arrives after the file view closed opens no diff", async () => {
  await withFileView();
  const slow = deferred<FileChange[]>();
  vi.mocked(api.commitFiles).mockReturnValue(slow.promise);
  fireEvent.click(await screen.findByText("subject 1"));
  fireEvent.keyDown(document.body, { key: "Escape" }); // closes the file view
  expect(screen.queryByText("subject 1")).toBeNull();
  await act(async () => slow.resolve([{ path: "src/a.ts", old_path: null, status: "Modified", additions: 1, deletions: 0, binary: false }]));
  expect(screen.queryByTestId("diff")).toBeNull();
  expect(screen.getByTestId("graph-pane").parentElement).not.toHaveClass("hidden");
});

test("a commitFiles answer that arrives after Show in graph opens no diff", async () => {
  await withFileView();
  const slow = deferred<FileChange[]>();
  vi.mocked(api.commitFiles).mockReturnValue(slow.promise);
  fireEvent.click(await screen.findByText("subject 1"));
  fireEvent.contextMenu(screen.getByText("subject 2"));
  await vi.waitFor(() => expect(showContextMenu).toHaveBeenCalled());
  const items = vi.mocked(showContextMenu).mock.calls[vi.mocked(showContextMenu).mock.calls.length - 1][0];
  act(() => items.find((i) => i.label === "Show in graph")!.action!());
  await act(async () => slow.resolve([{ path: "src/a.ts", old_path: null, status: "Modified", additions: 1, deletions: 0, binary: false }]));
  expect(screen.queryByTestId("diff")).toBeNull();
});

// Final fix wave: the menus' File history / Blame while a diff is open, and a fresh view per file.
test("File history chosen while a diff is open closes the diff and shows the history", async () => {
  await withFileView({ path: "other.ts", rev: "a".repeat(40), mode: "history" });
  fireEvent.click(screen.getByRole("button", { name: "Close file view" }));
  act(() => detailsProps[detailsProps.length - 1].onOpenFile({ path: "src/a.ts" }, null));
  expect(screen.getByTestId("diff")).toBeInTheDocument();
  act(() => detailsProps[detailsProps.length - 1].onFileView!({ path: "src/a.ts", rev: "a".repeat(40), mode: "history" }));
  expect(screen.queryByTestId("diff")).toBeNull();
  const row = await screen.findByText("subject 1");
  expect(row.closest(".centre-file")).not.toHaveClass("hidden");
});

test("a working-copy file's Blame chosen while its diff is open shows the blame, not the diff", async () => {
  vi.mocked(api.getTabs).mockReset().mockResolvedValueOnce(repoTab);
  vi.mocked(api.fileBlame).mockReset().mockResolvedValue({ chunks: [], lines: [], too_large: false, binary: false });
  render(<App />);
  await screen.findByTestId("graph-pane");
  act(() => lastPane().wip!.onSelect());
  await screen.findByTestId("wip-panel");
  act(() => wipPanelProps[wipPanelProps.length - 1].onOpenFile({ path: "x.ts", old_path: null, status: "Modified" }, false));
  expect(screen.getByTestId("diff")).toBeInTheDocument();
  act(() => wipPanelProps[wipPanelProps.length - 1].onFileView!({ path: "x.ts", rev: null, mode: "blame" }));
  expect(screen.queryByTestId("diff")).toBeNull();
  await vi.waitFor(() => expect(api.fileBlame).toHaveBeenCalledWith("/r", "x.ts", null));
});

test("a history-row diff still on its way is dropped when another file view opens or the mode switches", async () => {
  await withFileView();
  const slow = deferred<FileChange[]>();
  vi.mocked(api.commitFiles).mockReturnValue(slow.promise);
  fireEvent.click(await screen.findByText("subject 1"));
  act(() => detailsProps[detailsProps.length - 1].onFileView!({ path: "b.ts", rev: "a".repeat(40), mode: "history" }));
  await act(async () => slow.resolve([{ path: "src/a.ts", old_path: null, status: "Modified", additions: 1, deletions: 0, binary: false }]));
  expect(screen.queryByTestId("diff")).toBeNull();

  const slow2 = deferred<FileChange[]>();
  vi.mocked(api.commitFiles).mockReturnValue(slow2.promise);
  fireEvent.click(await screen.findByText("subject 1"));
  fireEvent.click(screen.getByRole("button", { name: "Blame" })); // the view's own switch
  await act(async () => slow2.resolve([{ path: "b.ts", old_path: null, status: "Modified", additions: 1, deletions: 0, binary: false }]));
  expect(screen.queryByTestId("diff")).toBeNull();
  expect(screen.getByRole("button", { name: "Blame" })).toHaveAttribute("aria-pressed", "true");
});

test("opening another file or commit mounts a fresh file view; switching History and Blame keeps it", async () => {
  await withFileView();
  await screen.findByText("subject 1");
  const first = document.querySelector(".fv-view");
  expect(first).not.toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Blame" }));
  fireEvent.click(screen.getByRole("button", { name: "History" }));
  expect(document.querySelector(".fv-view")).toBe(first);
  act(() => detailsProps[detailsProps.length - 1].onFileView!({ path: "b.ts", rev: "a".repeat(40), mode: "history" }));
  const second = document.querySelector(".fv-view");
  expect(second).not.toBe(first);
  act(() => detailsProps[detailsProps.length - 1].onFileView!({ path: "b.ts", rev: "b".repeat(40), mode: "history" }));
  expect(document.querySelector(".fv-view")).not.toBe(second);
});

// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import type { TabsView } from "./types";

vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));
const listeners: Record<string, () => void> = {};
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (name: string, cb: () => void) => {
    listeners[name] = cb;
    return () => {
      delete listeners[name];
    };
  }),
}));
vi.mock("./api", () => ({
  getTabs: vi.fn(),
  openRepoTab: vi.fn(),
  closeTab: vi.fn(),
  setActiveTab: vi.fn(),
  openInEditor: vi.fn(),
  revealInFinder: vi.fn(),
}));
vi.mock("./menu", () => ({ showContextMenu: vi.fn() }));
vi.mock("./details/CommitDetails", () => ({
  CommitDetails: (props: { sha: string; onOpenFile: (f: unknown, p: number | null) => void; onJump: (s: string) => void }) => {
    detailsProps.push(props);
    return <div data-testid="details" />;
  },
}));
vi.mock("./diff/DiffView", () => ({
  DiffView: (props: { onClose: () => void }) => <button data-testid="diff" onClick={props.onClose} />,
}));
const detailsProps: { sha: string; onOpenFile: (f: unknown, p: number | null) => void; onJump: (s: string) => void }[] = [];

const graphPaneProps: { root: string; onJumpMissing: (sha: string) => void; onSelect: (sha: string) => void; jumpTo: { sha: string; nonce: number } | null }[] = [];
vi.mock("./graph/GraphPane", () => ({
  GraphPane: (props: (typeof graphPaneProps)[number]) => {
    graphPaneProps.push(props);
    return <div data-testid="graph-pane" />;
  },
}));

const lastPane = () => graphPaneProps[graphPaneProps.length - 1];

import App from "./App";
import * as api from "./api";
import { showContextMenu } from "./menu";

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
    expect(screen.getByRole("status")).toHaveTextContent("Commit is hidden by the current filter");
    expect(screen.queryByRole("alert")).toBeNull();
    act(() => vi.advanceTimersByTime(4000));
    expect(screen.queryByRole("status")).toBeNull();
  } finally {
    vi.useRealTimers();
  }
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
  items[0].action();
  expect(api.openInEditor).toHaveBeenCalledWith("/r");
  items[1].action();
  expect(await screen.findByRole("status")).toHaveTextContent("File not found: /r");
  items[2].action();
  expect(api.closeTab).toHaveBeenCalledWith("/r");
});

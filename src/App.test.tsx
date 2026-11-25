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
}));

const graphPaneProps: { root: string; onJumpMissing: (sha: string) => void }[] = [];
vi.mock("./graph/GraphPane", () => ({
  GraphPane: (props: { root: string; onJumpMissing: (sha: string) => void }) => {
    graphPaneProps.push(props);
    return <div data-testid="graph-pane" />;
  },
}));

const lastPane = () => graphPaneProps[graphPaneProps.length - 1];

import App from "./App";
import * as api from "./api";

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

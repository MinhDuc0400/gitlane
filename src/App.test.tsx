// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import type { TabsView } from "./types";

vi.mock("@tauri-apps/plugin-dialog", () => ({ open: vi.fn() }));
vi.mock("./api", () => ({
  getTabs: vi.fn(),
  openRepoTab: vi.fn(),
  closeTab: vi.fn(),
  setActiveTab: vi.fn(),
}));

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

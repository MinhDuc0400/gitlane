// @vitest-environment jsdom
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { FileCommit, FileHistory } from "../types";

vi.mock("../api", () => ({ fileHistory: vi.fn() }));

import * as api from "../api";
import { useFileHistory } from "./useFileHistory";

beforeEach(() => vi.resetAllMocks());
afterEach(cleanup);

const commit = (n: number, over: Partial<FileCommit> = {}): FileCommit => ({
  sha: String(n).repeat(40).slice(0, 40),
  summary: `commit ${n}`,
  author: "Ada",
  time: 1_700_000_000 + n,
  path: "a.ts",
  status: "M",
  old_path: null,
  ...over,
});
const page = (commits: FileCommit[], more = false): FileHistory => ({ commits, more });

function deferred<T>() {
  let resolve!: (v: T) => void;
  let reject!: (e: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

test("loads page 1 from skip 0", async () => {
  vi.mocked(api.fileHistory).mockResolvedValue(page([commit(1), commit(2)], true));
  const { result } = renderHook(() => useFileHistory("/r", "a.ts", null));
  expect(result.current.loading).toBe(true);
  expect(result.current.commits).toEqual([]);
  await waitFor(() => expect(result.current.loading).toBe(false));
  expect(api.fileHistory).toHaveBeenCalledWith("/r", "a.ts", null, 0);
  expect(result.current.commits.map((c) => c.summary)).toEqual(["commit 1", "commit 2"]);
  expect(result.current.more).toBe(true);
  expect(result.current.error).toBeNull();
});

test("loadMore appends and asks for skip = the rows so far", async () => {
  vi.mocked(api.fileHistory)
    .mockResolvedValueOnce(page([commit(1), commit(2)], true))
    .mockResolvedValueOnce(page([commit(3)], false));
  const { result } = renderHook(() => useFileHistory("/r", "a.ts", "b".repeat(40)));
  await waitFor(() => expect(result.current.more).toBe(true));
  act(() => result.current.loadMore());
  await waitFor(() => expect(result.current.commits).toHaveLength(3));
  expect(api.fileHistory).toHaveBeenLastCalledWith("/r", "a.ts", "b".repeat(40), 2);
  expect(result.current.more).toBe(false);
  expect(result.current.loading).toBe(false);
});

test("a slow response for a previous path is ignored", async () => {
  const slow = deferred<FileHistory>();
  vi.mocked(api.fileHistory).mockReturnValueOnce(slow.promise).mockResolvedValueOnce(page([commit(5)]));
  const { result, rerender } = renderHook(({ path }) => useFileHistory("/r", path, null), {
    initialProps: { path: "old.ts" },
  });
  rerender({ path: "new.ts" });
  await waitFor(() => expect(result.current.commits.map((c) => c.summary)).toEqual(["commit 5"]));
  await act(async () => slow.resolve(page([commit(9)], true)));
  expect(result.current.commits.map((c) => c.summary)).toEqual(["commit 5"]);
  expect(result.current.more).toBe(false);
});

test("a changed rev or root reloads from the start", async () => {
  vi.mocked(api.fileHistory).mockResolvedValue(page([commit(1)]));
  const { rerender } = renderHook(({ root, rev }) => useFileHistory(root, "a.ts", rev), {
    initialProps: { root: "/r", rev: null as string | null },
  });
  await waitFor(() => expect(api.fileHistory).toHaveBeenCalledTimes(1));
  rerender({ root: "/r", rev: "c".repeat(40) });
  await waitFor(() => expect(api.fileHistory).toHaveBeenCalledTimes(2));
  expect(api.fileHistory).toHaveBeenLastCalledWith("/r", "a.ts", "c".repeat(40), 0);
  rerender({ root: "/s", rev: "c".repeat(40) });
  await waitFor(() => expect(api.fileHistory).toHaveBeenCalledTimes(3));
  expect(api.fileHistory).toHaveBeenLastCalledWith("/s", "a.ts", "c".repeat(40), 0);
});

test("a loadMore answer that arrives after the path changed is dropped", async () => {
  const more = deferred<FileHistory>();
  vi.mocked(api.fileHistory)
    .mockResolvedValueOnce(page([commit(1)], true))
    .mockReturnValueOnce(more.promise)
    .mockResolvedValueOnce(page([commit(7)]));
  const { result, rerender } = renderHook(({ path }) => useFileHistory("/r", path, null), {
    initialProps: { path: "a.ts" },
  });
  await waitFor(() => expect(result.current.more).toBe(true));
  act(() => result.current.loadMore());
  rerender({ path: "b.ts" });
  await waitFor(() => expect(result.current.commits.map((c) => c.summary)).toEqual(["commit 7"]));
  await act(async () => more.resolve(page([commit(2)])));
  expect(result.current.commits.map((c) => c.summary)).toEqual(["commit 7"]);
});

test("an error surfaces as text; a failed loadMore keeps the rows", async () => {
  vi.mocked(api.fileHistory).mockRejectedValueOnce("fatal: bad revision");
  const first = renderHook(() => useFileHistory("/r", "a.ts", null));
  await waitFor(() => expect(first.result.current.error).toBe("fatal: bad revision"));
  expect(first.result.current.loading).toBe(false);
  first.unmount();

  vi.mocked(api.fileHistory)
    .mockResolvedValueOnce(page([commit(1)], true))
    .mockRejectedValueOnce(new Error("boom"));
  const { result } = renderHook(() => useFileHistory("/r", "b.ts", null));
  await waitFor(() => expect(result.current.more).toBe(true));
  act(() => result.current.loadMore());
  await waitFor(() => expect(result.current.error).toBe("boom"));
  expect(result.current.commits).toHaveLength(1);
  expect(result.current.loading).toBe(false);
});

test("two synchronous loadMore calls ask for the next page once", async () => {
  const next = deferred<FileHistory>();
  vi.mocked(api.fileHistory).mockResolvedValueOnce(page([commit(1), commit(2)], true)).mockReturnValueOnce(next.promise);
  const { result } = renderHook(() => useFileHistory("/r", "a.ts", null));
  await waitFor(() => expect(result.current.more).toBe(true));
  act(() => {
    result.current.loadMore();
    result.current.loadMore();
  });
  expect(api.fileHistory).toHaveBeenCalledTimes(2);
  await act(async () => next.resolve(page([commit(3)])));
  expect(result.current.commits).toHaveLength(3);
});

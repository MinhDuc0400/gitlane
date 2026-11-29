// @vitest-environment jsdom
import { cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { Blame } from "../types";

vi.mock("../api", () => ({ fileBlame: vi.fn() }));

import * as api from "../api";
import { useBlame } from "./useBlame";

beforeEach(() => vi.resetAllMocks());
afterEach(cleanup);

const blame = (...lines: string[]): Blame => ({ chunks: [], lines, too_large: false, binary: false });

function deferred<T>() {
  let resolve!: (v: T) => void;
  let reject!: (e: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

test("loads the blame of the file at the revision", async () => {
  vi.mocked(api.fileBlame).mockResolvedValue(blame("a", "b"));
  const { result } = renderHook(() => useBlame("/r", "a.ts", "c".repeat(40)));
  expect(result.current).toEqual({ blame: null, loading: true, error: null });
  await waitFor(() => expect(result.current.loading).toBe(false));
  expect(api.fileBlame).toHaveBeenCalledWith("/r", "a.ts", "c".repeat(40));
  expect(result.current.blame?.lines).toEqual(["a", "b"]);
  expect(result.current.error).toBeNull();
});

test("the working copy is asked for with a null revision", async () => {
  vi.mocked(api.fileBlame).mockResolvedValue(blame("a"));
  const { result } = renderHook(() => useBlame("/r", "a.ts", null));
  await waitFor(() => expect(result.current.loading).toBe(false));
  expect(api.fileBlame).toHaveBeenCalledWith("/r", "a.ts", null);
});

test("a failure is reported as text and leaves no blame", async () => {
  vi.mocked(api.fileBlame).mockRejectedValue("fatal: no such path");
  const { result } = renderHook(() => useBlame("/r", "a.ts", null));
  await waitFor(() => expect(result.current.loading).toBe(false));
  expect(result.current.error).toBe("fatal: no such path");
  expect(result.current.blame).toBeNull();
});

test("a response that arrives after the request was superseded is ignored", async () => {
  const slow = deferred<Blame>();
  vi.mocked(api.fileBlame).mockReturnValueOnce(slow.promise).mockResolvedValueOnce(blame("new"));
  const { result, rerender } = renderHook(({ path }) => useBlame("/r", path, null), { initialProps: { path: "old.ts" } });
  rerender({ path: "new.ts" });
  await waitFor(() => expect(result.current.blame?.lines).toEqual(["new"]));
  slow.resolve(blame("old"));
  await new Promise((r) => setTimeout(r, 0));
  expect(result.current.blame?.lines).toEqual(["new"]);
});

test("a late failure of a superseded request is ignored too", async () => {
  const slow = deferred<Blame>();
  vi.mocked(api.fileBlame).mockReturnValueOnce(slow.promise).mockResolvedValueOnce(blame("new"));
  const { result, rerender } = renderHook(({ rev }) => useBlame("/r", "a.ts", rev), { initialProps: { rev: null as string | null } });
  rerender({ rev: "d".repeat(40) });
  await waitFor(() => expect(result.current.blame?.lines).toEqual(["new"]));
  slow.reject("boom");
  await new Promise((r) => setTimeout(r, 0));
  expect(result.current.error).toBeNull();
  expect(result.current.blame?.lines).toEqual(["new"]);
});

test("the previous file's blame is not shown while the next one loads", async () => {
  const next = deferred<Blame>();
  vi.mocked(api.fileBlame).mockResolvedValueOnce(blame("old")).mockReturnValueOnce(next.promise);
  const { result, rerender } = renderHook(({ path }) => useBlame("/r", path, null), { initialProps: { path: "old.ts" } });
  await waitFor(() => expect(result.current.blame?.lines).toEqual(["old"]));
  rerender({ path: "new.ts" });
  expect(result.current).toEqual({ blame: null, loading: true, error: null });
  next.resolve(blame("new"));
  await waitFor(() => expect(result.current.blame?.lines).toEqual(["new"]));
});

test("unmounting drops the pending response", async () => {
  const slow = deferred<Blame>();
  vi.mocked(api.fileBlame).mockReturnValue(slow.promise);
  const { unmount } = renderHook(() => useBlame("/r", "a.ts", null));
  unmount();
  slow.resolve(blame("x")); // would warn about a state update after unmount if it were applied
  await new Promise((r) => setTimeout(r, 0));
});

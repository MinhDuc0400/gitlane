// @vitest-environment jsdom
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { WorkingStatus } from "../types";

const listeners: Record<string, (e: { payload: unknown }) => void> = {};
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (name: string, cb: (e: { payload: unknown }) => void) => {
    listeners[name] = cb;
    return () => {
      delete listeners[name];
    };
  }),
}));
vi.mock("../api", () => ({ workingStatus: vi.fn() }));

import * as api from "../api";
import { useWorkingStatus } from "./useWorkingStatus";

const st = (branch: string): WorkingStatus => ({
  head: null,
  branch,
  upstream: null,
  ahead: 0,
  behind: 0,
  staged: [],
  unstaged: [],
  conflicted: [],
  operation: null,
});
const changed = (root: string, refs: boolean, worktree: boolean) => ({ payload: { root, generation: 1, refs, worktree } });
function deferred<T>() {
  let resolve!: (v: T) => void;
  const promise = new Promise<T>((r) => (resolve = r));
  return { promise, resolve };
}

beforeEach(() => vi.resetAllMocks());
afterEach(cleanup);

test("reloads on a worktree change of its root and ignores other roots", async () => {
  vi.mocked(api.workingStatus).mockResolvedValueOnce(st("one")).mockResolvedValueOnce(st("two"));
  const { result } = renderHook(() => useWorkingStatus("/r", vi.fn()));
  await waitFor(() => expect(result.current.status?.branch).toBe("one"));
  expect(result.current.version).toBe(1);
  await waitFor(() => expect(listeners["repo-changed"]).toBeDefined());

  await act(async () => listeners["repo-changed"](changed("/other", true, true)));
  expect(api.workingStatus).toHaveBeenCalledTimes(1);
  await act(async () => listeners["repo-changed"](changed("/r", false, false)));
  expect(api.workingStatus).toHaveBeenCalledTimes(1);

  await act(async () => listeners["repo-changed"](changed("/r", false, true)));
  await waitFor(() => expect(result.current.status?.branch).toBe("two"));
  expect(result.current.version).toBe(2);
});

test("a late reply for an old root is dropped", async () => {
  const slow = deferred<WorkingStatus>();
  vi.mocked(api.workingStatus).mockReturnValueOnce(slow.promise).mockResolvedValueOnce(st("b"));
  const { result, rerender } = renderHook(({ root }) => useWorkingStatus(root, vi.fn()), {
    initialProps: { root: "/a" },
  });
  rerender({ root: "/b" });
  await waitFor(() => expect(result.current.status?.branch).toBe("b"));
  await act(async () => slow.resolve(st("a")));
  expect(result.current.status?.branch).toBe("b");
  expect(result.current.version).toBe(1);
});

test("a failed load goes to onError", async () => {
  vi.mocked(api.workingStatus).mockRejectedValueOnce("boom");
  const onError = vi.fn();
  renderHook(() => useWorkingStatus("/r", onError));
  await waitFor(() => expect(onError).toHaveBeenCalledWith("boom"));
});

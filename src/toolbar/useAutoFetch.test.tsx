// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { OpOutcome } from "../ops/useOps";
import { useAutoFetch } from "./useAutoFetch";

const ok: OpOutcome = { ok: true, result: { message: null, restore: null, open_path: null, skipped: false } };
const failed = (error: string): OpOutcome => ({ ok: false, error, cancelled: false });
const MIN = 60_000;

beforeEach(() => vi.useFakeTimers());
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

const advance = (ms: number) => act(async () => void (await vi.advanceTimersByTimeAsync(ms)));

test("every minute: the first background fetch runs at 60 s", async () => {
  const fetch = vi.fn(async () => ok);
  renderHook(() => useAutoFetch("/r", 1, fetch));
  await advance(MIN - 1);
  expect(fetch).not.toHaveBeenCalled();
  await advance(1);
  expect(fetch).toHaveBeenCalledTimes(1);
  await advance(MIN);
  expect(fetch).toHaveBeenCalledTimes(2);
});

test("0 minutes (off) or no repo: never fetches", async () => {
  const fetch = vi.fn(async () => ok);
  renderHook(() => useAutoFetch("/r", 0, fetch));
  renderHook(() => useAutoFetch(null, 1, fetch));
  await advance(30 * MIN);
  expect(fetch).not.toHaveBeenCalled();
});

test("a root or interval change restarts the timer", async () => {
  const fetch = vi.fn(async () => ok);
  const { rerender } = renderHook(({ root, minutes }) => useAutoFetch(root, minutes, fetch), {
    initialProps: { root: "/a", minutes: 1 },
  });
  await advance(MIN / 2);
  rerender({ root: "/b", minutes: 1 });
  await advance(MIN / 2);
  expect(fetch).not.toHaveBeenCalled();
  await advance(MIN / 2);
  expect(fetch).toHaveBeenCalledTimes(1);
  rerender({ root: "/b", minutes: 5 });
  await advance(4 * MIN);
  expect(fetch).toHaveBeenCalledTimes(1);
  await advance(MIN);
  expect(fetch).toHaveBeenCalledTimes(2);
});

test("a tick is skipped while the previous background fetch still runs", async () => {
  let finish!: (o: OpOutcome) => void;
  const fetch = vi.fn(() => new Promise<OpOutcome>((r) => (finish = r)));
  renderHook(() => useAutoFetch("/r", 1, fetch));
  await advance(3 * MIN);
  expect(fetch).toHaveBeenCalledTimes(1);
  await act(async () => finish(ok));
  await advance(MIN);
  expect(fetch).toHaveBeenCalledTimes(2);
});

test("a failure sets lastError; the next success clears it", async () => {
  const fetch = vi.fn<() => Promise<OpOutcome>>(async () => failed("fatal: unable to access"));
  const { result } = renderHook(() => useAutoFetch("/r", 1, fetch));
  expect(result.current.lastError).toBeNull();
  await advance(MIN);
  expect(result.current.lastError).toBe("fatal: unable to access");
  fetch.mockImplementation(async () => ok);
  await advance(MIN);
  expect(result.current.lastError).toBeNull();
});

test("a cancelled background fetch is not a failure", async () => {
  const fetch = vi.fn(async (): Promise<OpOutcome> => ({ ok: false, error: "Cancelled", cancelled: true }));
  const { result } = renderHook(() => useAutoFetch("/r", 1, fetch));
  await advance(MIN);
  expect(fetch).toHaveBeenCalledTimes(1);
  expect(result.current.lastError).toBeNull();
});

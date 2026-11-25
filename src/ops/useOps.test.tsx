// @vitest-environment jsdom
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { OpOutputEvent, OpResult } from "../types";

const listeners: Record<string, (e: { payload: unknown }) => void> = {};
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (name: string, cb: (e: { payload: unknown }) => void) => {
    listeners[name] = cb;
    return () => {
      delete listeners[name];
    };
  }),
}));
vi.mock("../api", () => ({ runOp: vi.fn(), opCancel: vi.fn() }));

import * as api from "../api";
import { useOps } from "./useOps";

const runOp = vi.mocked(api.runOp);
const opCancel = vi.mocked(api.opCancel);

const OK: OpResult = { message: null, restore: null, open_path: null, skipped: false };

function deferred<T>() {
  let resolve!: (v: T) => void;
  let reject!: (e: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

const flush = () => act(async () => {});

beforeEach(() => {
  runOp.mockReset();
  opCancel.mockReset();
  opCancel.mockResolvedValue(true);
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

function setup(onError = vi.fn()) {
  const hook = renderHook(() => useOps("/repo", onError));
  return { hook, onError };
}

test("ops_run_one_at_a_time", async () => {
  const first = deferred<OpResult>();
  const second = deferred<OpResult>();
  runOp.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise);
  const { hook } = setup();
  let p1!: Promise<unknown>, p2!: Promise<unknown>;
  act(() => {
    p1 = hook.result.current.run({ kind: "StageAll" });
    p2 = hook.result.current.run({ kind: "UnstageAll" });
  });
  await flush();
  expect(runOp).toHaveBeenCalledTimes(1);
  expect(runOp.mock.calls[0][0]).toBe("/repo");
  expect(runOp.mock.calls[0][2]).toEqual({ kind: "StageAll" });
  expect(hook.result.current.busy).toBe(true);
  first.resolve(OK);
  await flush();
  expect(await p1).toEqual({ ok: true, result: OK });
  expect(runOp).toHaveBeenCalledTimes(2);
  expect(runOp.mock.calls[1][2]).toEqual({ kind: "UnstageAll" });
  // Every op gets its own id.
  expect(runOp.mock.calls[1][1]).not.toBe(runOp.mock.calls[0][1]);
  second.resolve(OK);
  await flush();
  expect(await p2).toEqual({ ok: true, result: OK });
  expect(hook.result.current.busy).toBe(false);
});

test("a failed op does not stop the queue", async () => {
  runOp.mockRejectedValueOnce("nope").mockResolvedValueOnce(OK);
  const { hook } = setup();
  let p1!: Promise<unknown>, p2!: Promise<unknown>;
  act(() => {
    p1 = hook.result.current.run({ kind: "StageAll" }, { quietError: true });
    p2 = hook.result.current.run({ kind: "UnstageAll" });
  });
  await flush();
  expect(await p1).toEqual({ ok: false, error: "nope", cancelled: false });
  expect(await p2).toEqual({ ok: true, result: OK });
});

const output = (op_id: number, line: string, stderr = false) =>
  act(() => listeners["op-output"]({ payload: { root: "/repo", op_id, line, stderr } satisfies OpOutputEvent }));

test("stream_op_shows_panel_with_lines", async () => {
  vi.useFakeTimers();
  const d = deferred<OpResult>();
  runOp.mockReturnValueOnce(d.promise);
  const { hook } = setup();
  act(() => {
    void hook.result.current.run({ kind: "Commit", message: "m", amend: false }, { stream: true, label: "Committing" });
  });
  await flush();
  expect(hook.result.current.panel).toEqual({ label: "Committing", lines: [], running: true, error: null });
  const id = runOp.mock.calls[0][1];
  output(id, "hook says hi");
  output(id + 1000, "someone else's op");
  output(id, "warning", true);
  expect(hook.result.current.panel?.lines).toEqual([
    { text: "hook says hi", stderr: false },
    { text: "warning", stderr: true },
  ]);
  d.resolve(OK);
  await flush();
  expect(hook.result.current.panel?.running).toBe(false);
  act(() => {
    vi.advanceTimersByTime(1400);
  });
  expect(hook.result.current.panel).not.toBeNull();
  act(() => {
    vi.advanceTimersByTime(200);
  });
  expect(hook.result.current.panel).toBeNull();
});

test("stream panel keeps the last 2,000 lines", async () => {
  runOp.mockReturnValueOnce(new Promise(() => {}));
  const { hook } = setup();
  act(() => {
    void hook.result.current.run({ kind: "StageAll" }, { stream: true, label: "x" });
  });
  await flush();
  const id = runOp.mock.calls[0][1];
  for (let i = 0; i < 2005; i++) output(id, `l${i}`);
  const lines = hook.result.current.panel!.lines;
  expect(lines).toHaveLength(2000);
  expect(lines[0].text).toBe("l5");
  expect(lines[1999].text).toBe("l2004");
});

test("failed stream op keeps the panel open until closed", async () => {
  vi.useFakeTimers();
  runOp.mockRejectedValueOnce("hook failed");
  const { hook, onError } = setup();
  act(() => {
    void hook.result.current.run({ kind: "StageAll" }, { stream: true, label: "Committing" });
  });
  await flush();
  expect(hook.result.current.panel).toMatchObject({ running: false, error: "hook failed" });
  expect(onError).toHaveBeenCalledWith("hook failed");
  act(() => {
    vi.advanceTimersByTime(5000);
  });
  expect(hook.result.current.panel).not.toBeNull();
  act(() => hook.result.current.closePanel());
  expect(hook.result.current.panel).toBeNull();
});

test("cancel_calls_opCancel_with_current_id", async () => {
  const d = deferred<OpResult>();
  runOp.mockResolvedValueOnce(OK).mockReturnValueOnce(d.promise);
  const { hook, onError } = setup();
  act(() => {
    void hook.result.current.run({ kind: "StageAll" });
  });
  await flush();
  let outcome!: Promise<unknown>;
  act(() => {
    outcome = hook.result.current.run({ kind: "Commit", message: "m", amend: false }, { stream: true });
  });
  await flush();
  const id = runOp.mock.calls[1][1];
  act(() => hook.result.current.cancel());
  expect(opCancel).toHaveBeenCalledWith(id);
  d.reject("Cancelled");
  await flush();
  expect(await outcome).toEqual({ ok: false, error: "Cancelled", cancelled: true });
  // The user asked for it: no error banner, the panel says so.
  expect(onError).not.toHaveBeenCalled();
  expect(hook.result.current.panel).toMatchObject({ running: false, error: "Cancelled" });
  // Nothing running: cancel is a no-op.
  opCancel.mockClear();
  act(() => hook.result.current.cancel());
  expect(opCancel).not.toHaveBeenCalled();
});

test("failure_calls_onError_unless_quiet", async () => {
  runOp.mockRejectedValueOnce("error: pathspec").mockRejectedValueOnce("quiet one");
  const { hook, onError } = setup();
  let a!: Promise<unknown>, b!: Promise<unknown>;
  act(() => {
    a = hook.result.current.run({ kind: "StageFiles", paths: ["x"] });
    b = hook.result.current.run({ kind: "StageFiles", paths: ["y"] }, { quietError: true });
  });
  await flush();
  expect(await a).toEqual({ ok: false, error: "error: pathspec", cancelled: false });
  expect(await b).toEqual({ ok: false, error: "quiet one", cancelled: false });
  expect(onError).toHaveBeenCalledTimes(1);
  expect(onError).toHaveBeenCalledWith("error: pathspec");
});

test("background_bypasses_queue", async () => {
  const d = deferred<OpResult>();
  runOp.mockReturnValueOnce(d.promise).mockResolvedValueOnce(OK);
  const { hook } = setup();
  act(() => {
    void hook.result.current.run({ kind: "StageAll" });
  });
  await flush();
  let bg!: Promise<unknown>;
  act(() => {
    bg = hook.result.current.run({ kind: "UnstageAll" }, { background: true, stream: true, label: "Fetching" });
  });
  await flush();
  expect(runOp).toHaveBeenCalledTimes(2);
  expect(await bg).toEqual({ ok: true, result: OK });
  expect(hook.result.current.panel).toBeNull();
  d.resolve(OK);
  await flush();
});

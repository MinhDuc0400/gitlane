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
  expect(onError).toHaveBeenCalledWith("hook failed", "/repo");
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

test("a cancel after HEAD moved is still a cancel, and carries the restore point", async () => {
  const restore = { label: "commit", before: "b0", after: "a1", branch: "refs/heads/main", mode: "Soft" as const };
  runOp.mockRejectedValueOnce({ message: "Cancelled", restore });
  const { hook, onError } = setup();
  let out!: Promise<unknown>;
  act(() => {
    out = hook.result.current.run({ kind: "Commit", message: "m", amend: false }, { stream: true });
  });
  await flush();
  expect(await out).toEqual({ ok: false, error: "Cancelled", cancelled: true, restore });
  expect(onError).not.toHaveBeenCalled();
  expect(hook.result.current.panel).toMatchObject({ running: false, error: "Cancelled" });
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
  expect(onError).toHaveBeenCalledWith("error: pathspec", "/repo");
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

function tabs(onError = vi.fn()) {
  const hook = renderHook(({ root }: { root: string | null }) => useOps(root, onError), {
    initialProps: { root: "/a" as string | null },
  });
  return { hook, onError };
}

test("queues_are_per_tab", async () => {
  const slow = deferred<OpResult>();
  runOp.mockReturnValueOnce(slow.promise).mockResolvedValueOnce(OK);
  const { hook } = tabs();
  act(() => {
    void hook.result.current.run({ kind: "StageAll" });
  });
  await flush();
  expect(hook.result.current.busy).toBe(true);
  hook.rerender({ root: "/b" });
  // Tab B has its own queue: idle, and its op starts at once although A's is still running.
  expect(hook.result.current.busy).toBe(false);
  let b!: Promise<unknown>;
  act(() => {
    b = hook.result.current.run({ kind: "UnstageAll" });
  });
  await flush();
  expect(runOp).toHaveBeenCalledTimes(2);
  expect(runOp.mock.calls[1][0]).toBe("/b");
  expect(await b).toEqual({ ok: true, result: OK });
  expect(hook.result.current.busy).toBe(false);
  hook.rerender({ root: "/a" });
  expect(hook.result.current.busy).toBe(true);
  slow.resolve(OK);
  await flush();
  expect(hook.result.current.busy).toBe(false);
});

test("a run keeps the root it was bound to after a tab switch", async () => {
  const first = deferred<OpResult>();
  runOp.mockReturnValueOnce(first.promise).mockResolvedValueOnce(OK);
  const { hook } = tabs();
  const runA = hook.result.current.run;
  act(() => {
    void runA({ kind: "StageAll" });
  });
  await flush();
  hook.rerender({ root: "/b" });
  act(() => {
    void runA({ kind: "UnstageAll" });
  });
  await flush();
  // Queued behind A's first op, on A.
  expect(runOp).toHaveBeenCalledTimes(1);
  first.resolve(OK);
  await flush();
  expect(runOp).toHaveBeenCalledTimes(2);
  expect(runOp.mock.calls[1][0]).toBe("/a");
});

test("output_panel_is_per_tab", async () => {
  runOp.mockReturnValueOnce(new Promise(() => {}));
  const { hook } = tabs();
  act(() => {
    void hook.result.current.run({ kind: "StageAll" }, { stream: true, label: "On A" });
  });
  await flush();
  const id = runOp.mock.calls[0][1];
  output(id, "a1");
  hook.rerender({ root: "/b" });
  expect(hook.result.current.panel).toBeNull();
  // A's op keeps streaming into A's panel while B is shown.
  output(id, "a2");
  expect(hook.result.current.panel).toBeNull();
  hook.rerender({ root: "/a" });
  expect(hook.result.current.panel).toMatchObject({ label: "On A", running: true });
  expect(hook.result.current.panel?.lines.map((l) => l.text)).toEqual(["a1", "a2"]);
});

test("cancel and closePanel act on the active tab only", async () => {
  runOp.mockReturnValueOnce(new Promise(() => {})).mockRejectedValueOnce("b failed");
  const { hook } = tabs();
  act(() => {
    void hook.result.current.run({ kind: "StageAll" }, { stream: true, label: "A" });
  });
  await flush();
  const idA = runOp.mock.calls[0][1];
  hook.rerender({ root: "/b" });
  act(() => {
    void hook.result.current.run({ kind: "StageAll" }, { stream: true, label: "B", quietError: true });
  });
  await flush();
  // Nothing runs on B: cancel there does not stop A.
  act(() => hook.result.current.cancel());
  expect(opCancel).not.toHaveBeenCalled();
  act(() => hook.result.current.closePanel());
  expect(hook.result.current.panel).toBeNull();
  hook.rerender({ root: "/a" });
  expect(hook.result.current.panel).toMatchObject({ label: "A" });
  act(() => hook.result.current.cancel());
  expect(opCancel).toHaveBeenCalledWith(idA);
});

test("closing_tab_releases_queue", async () => {
  const a = deferred<OpResult>();
  const b = deferred<OpResult>();
  runOp.mockReturnValueOnce(a.promise).mockReturnValueOnce(b.promise).mockResolvedValue(OK);
  const { hook, onError } = tabs();
  let a1!: Promise<unknown>, a2!: Promise<unknown>, b1!: Promise<unknown>;
  act(() => {
    a1 = hook.result.current.run({ kind: "StageAll" }, { stream: true, label: "A" });
    a2 = hook.result.current.run({ kind: "UnstageAll" });
  });
  await flush();
  const idA = runOp.mock.calls[0][1];
  hook.rerender({ root: "/b" });
  act(() => {
    b1 = hook.result.current.run({ kind: "StageAll" });
  });
  await flush();
  const idB = runOp.mock.calls[1][1];
  act(() => hook.result.current.release("/a"));
  expect(opCancel).toHaveBeenCalledTimes(1);
  expect(opCancel).toHaveBeenCalledWith(idA);
  a.reject("Cancelled");
  await flush();
  expect(await a1).toEqual({ ok: false, error: "Cancelled", cancelled: true });
  // A's queued op is dropped, never run.
  expect(await a2).toEqual({ ok: false, error: "Cancelled", cancelled: true });
  expect(runOp).toHaveBeenCalledTimes(2);
  expect(onError).not.toHaveBeenCalled();
  // B is untouched.
  expect(opCancel).not.toHaveBeenCalledWith(idB);
  expect(hook.result.current.busy).toBe(true);
  b.resolve(OK);
  await flush();
  expect(await b1).toEqual({ ok: true, result: OK });
  expect(hook.result.current.busy).toBe(false);
  // A reopened tab starts with an empty queue and no panel.
  hook.rerender({ root: "/a" });
  expect(hook.result.current.busy).toBe(false);
  expect(hook.result.current.panel).toBeNull();
});

test("onError names the root the failed op ran on", async () => {
  const a = deferred<OpResult>();
  runOp.mockReturnValueOnce(a.promise);
  const { hook, onError } = tabs();
  act(() => {
    void hook.result.current.run({ kind: "StageAll" });
  });
  await flush();
  hook.rerender({ root: "/b" });
  a.reject("boom");
  await flush();
  expect(onError).toHaveBeenCalledWith("boom", "/a");
});

test("runningLabel names a root's running op until it ends", async () => {
  const a = deferred<OpResult>();
  runOp.mockReturnValueOnce(a.promise).mockReturnValueOnce(new Promise(() => {}));
  const { hook } = tabs();
  expect(hook.result.current.runningLabel("/a")).toBeNull();
  act(() => {
    void hook.result.current.run({ kind: "Push", force: false }, { stream: true, label: "Push" });
  });
  await flush();
  hook.rerender({ root: "/b" });
  expect(hook.result.current.runningLabel("/a")).toBe("Push");
  expect(hook.result.current.runningLabel("/b")).toBeNull();
  a.resolve(OK);
  await flush();
  expect(hook.result.current.runningLabel("/a")).toBeNull();
  // Without a label the op's kind stands in; a background op is not "running" in the queue.
  act(() => {
    void hook.result.current.run({ kind: "StageAll" });
  });
  await flush();
  expect(hook.result.current.runningLabel("/b")).toBe("StageAll");
});

// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi, type Mock } from "vitest";
import type { MenuEntry } from "../menu";
import type { OpOutcome, RunOp } from "../ops/useOps";
import type { Prompt } from "../dialogs/InputDialog";
import type { StashEntry, WorkingStatus } from "../types";

vi.mock("../api", () => ({}));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(async () => () => undefined) }));
vi.mock("../menu", () => ({ showContextMenu: vi.fn() }));
vi.mock("../dialogs/confirm", () => ({ confirmAction: vi.fn() }));

import { confirmAction } from "../dialogs/confirm";
import { showContextMenu } from "../menu";
import { Toolbar, type ToastFn } from "./Toolbar";

const status = (over: Partial<WorkingStatus> = {}): WorkingStatus => ({
  head: "h",
  branch: "main",
  upstream: "origin/main",
  ahead: 0,
  behind: 0,
  staged: [],
  unstaged: [],
  conflicted: [],
  operation: null,
  ...over,
});
const ok = (message: string | null = null): OpOutcome => ({
  ok: true,
  result: { message, restore: null, open_path: null, skipped: false },
});
const failed = (error: string): OpOutcome => ({ ok: false, error, cancelled: false });

// The main buttons (their names include any badge), not the ▾ "… options" buttons.
const PUSH = /^Push(↑\d+)?$/;
const PULL = /^Pull(↓\d+)?$/;
const FETCH = /^Fetch$/;

let run: Mock<RunOp>;
let toast: Mock<ToastFn>;
beforeEach(() => {
  vi.resetAllMocks();
  localStorage.clear();
  run = vi.fn<RunOp>(async () => ok());
  toast = vi.fn<ToastFn>();
  prompt = vi.fn<Prompt>();
});
afterEach(cleanup);

let prompt: Mock<Prompt>;
const stash0 = { index: 0, name: "stash@{0}", sha: "s0", message: "WIP" };
const bar = (s: WorkingStatus | null = status(), stashes: StashEntry[] = [], busy = false) =>
  render(<Toolbar root="/repo" status={s} ops={{ run, busy }} toast={toast} stashes={stashes} prompt={prompt} />);
const click = (name: string | RegExp) => act(async () => void fireEvent.click(screen.getByRole("button", { name })));

/** Opens the ▾ menu `name` and returns its entries. */
async function menu(name: string): Promise<MenuEntry[]> {
  vi.mocked(showContextMenu).mockResolvedValue();
  await click(name);
  const calls = vi.mocked(showContextMenu).mock.calls;
  return calls[calls.length - 1][0];
}
const pick = (items: MenuEntry[], label: string) =>
  act(async () => {
    const item = items.find((i) => i.label.endsWith(label));
    if (!item) throw new Error(`no item ${label} in ${items.map((i) => i.label).join(", ")}`);
    item.action!();
  });

test("Push runs a streamed, non-forced push and toasts its message", async () => {
  run.mockResolvedValue(ok("Pushed main"));
  bar();
  await click(PUSH);
  expect(run).toHaveBeenCalledWith({ kind: "Push", force: false }, expect.objectContaining({ stream: true }));
  expect(toast).toHaveBeenCalledWith("Pushed main");
});

test("a non-fast-forward rejection offers a confirmed force push", async () => {
  run.mockResolvedValueOnce(failed(" ! [rejected]        main -> main (non-fast-forward)\nerror: failed to push some refs"));
  bar(status({ branch: "feature", upstream: "origin/feature" }));
  await click(PUSH);
  expect(toast).toHaveBeenCalledWith("Push was rejected.", { label: "Force push…", run: expect.any(Function) });
  const action = toast.mock.calls[0][1]!;

  vi.mocked(confirmAction).mockResolvedValueOnce(false);
  await act(async () => action.run());
  expect(run).toHaveBeenCalledTimes(1);

  vi.mocked(confirmAction).mockResolvedValueOnce(true);
  await act(async () => action.run());
  expect(confirmAction).toHaveBeenCalledWith(
    "Force push feature? This overwrites origin/feature on the remote. It is refused if the remote has commits you haven't integrated.",
    "Force push",
  );
  expect(run).toHaveBeenLastCalledWith({ kind: "Push", force: true }, expect.objectContaining({ stream: true }));
});

test("the Push menu's force push uses the same confirm", async () => {
  bar();
  const items = await menu("Push options");
  expect(items.map((i) => i.label)).toEqual(["Force push (with lease)…"]);
  vi.mocked(confirmAction).mockResolvedValueOnce(true);
  await pick(items, "Force push (with lease)…");
  expect(confirmAction).toHaveBeenCalledWith(
    "Force push main? This overwrites origin/main on the remote. It is refused if the remote has commits you haven't integrated.",
    "Force push",
  );
  expect(run).toHaveBeenCalledWith({ kind: "Push", force: true }, expect.objectContaining({ stream: true }));
});

test("on a detached HEAD the force push item is disabled and never asks", async () => {
  bar(status({ branch: null, upstream: null }));
  const items = await menu("Push options");
  expect(items[0]).toMatchObject({ label: "Force push (with lease)…", enabled: false });
  await pick(items, "Force push (with lease)…");
  expect(confirmAction).not.toHaveBeenCalled();
  expect(run).not.toHaveBeenCalled();
  expect(toast).toHaveBeenCalledWith("You are not on a branch. Create a branch first, then push.");
});

test("a push the remote is ahead of says to pull first", async () => {
  run.mockResolvedValueOnce(failed(" ! [rejected]        main -> main (fetch first)\nerror: failed to push some refs"));
  bar();
  await click(PUSH);
  expect(toast).toHaveBeenCalledWith("The remote has commits you don't have. Pull first.");
});

test("choosing Pull (rebase) stores the mode and pulls; Pull then uses it", async () => {
  bar();
  await click(PULL);
  expect(run).toHaveBeenLastCalledWith({ kind: "Pull", mode: "Default" }, expect.objectContaining({ stream: true }));
  const items = await menu("Pull options");
  expect(items.map((i) => i.label)).toEqual([
    "Pull (repo default)",
    "Pull (merge)",
    "Pull (rebase)",
    "Pull (fast-forward only)",
  ]);
  await pick(items, "Pull (rebase)");
  expect(localStorage.getItem("gitlane.pull.mode")).toBe("Rebase");
  expect(run).toHaveBeenLastCalledWith({ kind: "Pull", mode: "Rebase" }, expect.objectContaining({ stream: true }));
  cleanup();
  bar();
  await click(PULL);
  expect(run).toHaveBeenLastCalledWith({ kind: "Pull", mode: "Rebase" }, expect.objectContaining({ stream: true }));
});

test("badges show ahead and behind counts", () => {
  bar(status({ ahead: 2, behind: 3 }));
  expect(screen.getByRole("button", { name: PUSH })).toHaveTextContent("↑2");
  expect(screen.getByRole("button", { name: PULL })).toHaveTextContent("↓3");
  cleanup();
  bar(status());
  expect(screen.getByRole("button", { name: PUSH })).not.toHaveTextContent("↑");
  expect(screen.getByRole("button", { name: PULL })).not.toHaveTextContent("↓");
});

test("Fetch runs a streamed manual fetch; its menu sets the auto-fetch interval", async () => {
  bar();
  await click(FETCH);
  expect(run).toHaveBeenCalledWith({ kind: "Fetch", background: false }, expect.objectContaining({ stream: true }));
  let items = await menu("Fetch options");
  expect(items.map((i) => i.label)).toEqual([
    "Auto-fetch: Off",
    "✓ Every minute",
    "Every 5 minutes",
    "Every 15 minutes",
  ]);
  await pick(items, "Auto-fetch: Off");
  expect(localStorage.getItem("gitlane.fetch.minutes")).toBe("0");
  items = await menu("Fetch options");
  expect(items[0].label).toBe("✓ Auto-fetch: Off");
});

test("a failed background fetch shows a red dot with the error as title", async () => {
  vi.useFakeTimers();
  try {
    run.mockResolvedValue(failed("fatal: Could not read from remote repository."));
    bar();
    expect(document.querySelector(".fetch-error")).toBeNull();
    await act(async () => void (await vi.advanceTimersByTimeAsync(60_000)));
    expect(run).toHaveBeenCalledWith({ kind: "Fetch", background: true }, { background: true, quietError: true });
    const dot = document.querySelector(".fetch-error");
    expect(dot).not.toBeNull();
    expect(screen.getByRole("button", { name: FETCH }).title).toContain("Could not read from remote repository.");
  } finally {
    vi.useRealTimers();
  }
});

test("Branch prompts for a name and creates it from HEAD", async () => {
  prompt.mockResolvedValueOnce({ name: "topic", checkout: true });
  bar();
  await click("Branch");
  expect(prompt).toHaveBeenCalledWith(
    expect.objectContaining({
      fields: [expect.objectContaining({ label: "Branch name" })],
      checkbox: { name: "checkout", label: "Check out", initial: true },
    }),
  );
  expect(run).toHaveBeenCalledWith({ kind: "CreateBranch", name: "topic", start: null, checkout: true });
});

test("a cancelled Branch prompt runs nothing", async () => {
  prompt.mockResolvedValueOnce(null);
  bar();
  await click("Branch");
  expect(run).not.toHaveBeenCalled();
});

test("Stash saves with the message, or null when blank", async () => {
  prompt.mockResolvedValueOnce({ message: "wip" });
  bar();
  await click("Stash");
  expect(run).toHaveBeenLastCalledWith({ kind: "StashSave", message: "wip" });
  prompt.mockResolvedValueOnce({ message: "" });
  await click("Stash");
  expect(run).toHaveBeenLastCalledWith({ kind: "StashSave", message: null });
});

test("Pop is disabled without stashes and pops the newest by sha otherwise", async () => {
  bar();
  expect((screen.getByRole("button", { name: "Pop" }) as HTMLButtonElement).disabled).toBe(true);
  cleanup();
  bar(status(), [stash0, { ...stash0, index: 1, name: "stash@{1}", sha: "s1" }]);
  await click("Pop");
  expect(run).toHaveBeenCalledWith({ kind: "StashPop", sha: "s0" });
});

test("toolbar_disabled_while_busy", async () => {
  const view = bar(status(), [], true);
  const names = [FETCH, PULL, PUSH, /^Branch$/, "Pull options", "Push options"];
  for (const name of names) expect(screen.getByRole("button", { name })).toBeDisabled();
  // Auto-fetch settings and the stash buttons stay usable.
  expect(screen.getByRole("button", { name: "Fetch options" })).toBeEnabled();
  expect(screen.getByRole("button", { name: /^Stash$/ })).toBeEnabled();
  // A disabled action's shortcut does not fire either.
  await act(async () => void fireEvent.keyDown(window, { key: "f", metaKey: true, shiftKey: true }));
  await act(async () => void fireEvent.keyDown(window, { key: "p", metaKey: true, shiftKey: true }));
  expect(run).not.toHaveBeenCalled();
  view.rerender(<Toolbar root="/repo" status={status()} ops={{ run, busy: false }} toast={toast} stashes={[]} prompt={prompt} />);
  for (const name of names) expect(screen.getByRole("button", { name })).toBeEnabled();
  await act(async () => void fireEvent.keyDown(window, { key: "f", metaKey: true, shiftKey: true }));
  expect(run).toHaveBeenCalledWith({ kind: "Fetch", background: false }, expect.objectContaining({ stream: true }));
});

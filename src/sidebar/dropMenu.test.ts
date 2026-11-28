import { expect, test, vi } from "vitest";
import type { WorkingStatus } from "../types";
import { dropMenu } from "./dropMenu";

const status = (operation: unknown = null) =>
  ({ branch: "main", operation, staged: [], unstaged: [], conflicted: [] }) as unknown as WorkingStatus;

function ctx(operation: unknown = null) {
  const run = vi.fn().mockResolvedValue({ ok: true, result: { message: "Merged." } });
  const toast = vi.fn();
  return {
    run,
    toast,
    c: { run, toast, prompt: vi.fn(), confirm: vi.fn().mockResolvedValue(true), status: status(operation) },
  };
}

const feature = { name: "feature", local: true };
const main = { name: "main", local: true };
const remote = { name: "origin/dev", local: false };

test("dropping onto the checked-out branch offers a merge", async () => {
  const { c, run, toast } = ctx();
  const items = dropMenu(feature, main, "main", c);
  expect(items).toHaveLength(1);
  expect(items[0].label).toBe("Merge feature into main");
  expect(items[0].enabled ?? true).toBe(true);
  items[0].action!();
  await vi.waitFor(() => expect(toast).toHaveBeenCalledWith("Merged."));
  expect(run).toHaveBeenCalledWith({ kind: "Merge", name: "feature", branch: "refs/heads/main" }, { stream: true, label: "Merge" });
});

test("a remote source merges by its remote-tracking name", () => {
  const { c, run } = ctx();
  const items = dropMenu(remote, main, "main", c);
  expect(items[0].label).toBe("Merge origin/dev into main");
  items[0].action!();
  expect(run).toHaveBeenCalledWith({ kind: "Merge", name: "origin/dev", branch: "refs/heads/main" }, { stream: true, label: "Merge" });
});

test("dragging the checked-out branch offers a rebase onto the target", async () => {
  const { c, run } = ctx();
  const items = dropMenu(main, remote, "main", c);
  expect(items).toHaveLength(1);
  expect(items[0].label).toBe("Rebase main onto origin/dev");
  items[0].action!();
  await vi.waitFor(() =>
    expect(run).toHaveBeenCalledWith(
      { kind: "RebaseOnto", onto: "origin/dev", autostash: false, branch: "refs/heads/main" },
      { stream: true, label: "Rebase onto" },
    ),
  );
});

test("neither branch checked out gives one disabled line", () => {
  const { c, run } = ctx();
  const items = dropMenu(feature, remote, "main", c);
  expect(items).toHaveLength(1);
  expect(items[0].label).toBe("Check out feature or origin/dev first.");
  expect(items[0].enabled).toBe(false);
  expect(run).not.toHaveBeenCalled();
});

test("a detached HEAD gives the check-out line too", () => {
  const { c } = ctx();
  const items = dropMenu(feature, main, null, c);
  expect(items[0].label).toBe("Check out feature or main first.");
  expect(items[0].enabled).toBe(false);
});

test("an operation in progress disables the actions", () => {
  const { c } = ctx({ kind: "Rebase" });
  expect(dropMenu(feature, main, "main", c)[0].enabled).toBe(false);
  expect(dropMenu(main, remote, "main", c)[0].enabled).toBe(false);
});

test("a merge with a restore point leaves its toast to the tracked run", async () => {
  const { c, run, toast } = ctx();
  const point = { label: "merge of feature", before: "b", after: "a", branch: "refs/heads/main", mode: "Keep" };
  run.mockResolvedValue({ ok: true, result: { message: "Merged.", restore: point } });
  dropMenu(feature, main, "main", c)[0].action!();
  await vi.waitFor(() => expect(run).toHaveBeenCalled());
  await Promise.resolve();
  await Promise.resolve();
  expect(toast).not.toHaveBeenCalled();
});

test("noop_merge_toasts_nothing_to_do", async () => {
  const { c, run, toast } = ctx();
  run.mockResolvedValue({ ok: true, result: { message: null, restore: null, open_path: null, skipped: false } });
  dropMenu(feature, main, "main", c)[0].action!();
  await vi.waitFor(() => expect(toast).toHaveBeenCalledWith("Nothing to do: merge of feature."));
  expect(toast).toHaveBeenCalledTimes(1);
});

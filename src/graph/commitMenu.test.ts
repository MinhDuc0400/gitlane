import { beforeEach, expect, test, vi } from "vitest";
import type { MenuEntry } from "../menu";
import type { OpOutcome } from "../ops/useOps";
import type { RestorePoint, WorkingStatus } from "../types";
import { commitMenu, patchFileName, type CommitMenuCtx } from "./commitMenu";
import { fakeRow } from "./testRows";

const row = fakeRow(0xabcdef, { summary: "Fix: the Thing / more" });
const sha7 = row.sha.slice(0, 7);
const ok: OpOutcome = { ok: true, result: { message: null, restore: null, open_path: null, skipped: false } };
const point: RestorePoint = { label: "Reset main", before: "b", after: "h", branch: "refs/heads/main", mode: "Mixed" };

const status = (over: Partial<WorkingStatus> = {}): WorkingStatus => ({
  head: "h", branch: "main", upstream: null, ahead: 0, behind: 0,
  staged: [], unstaged: [], conflicted: [], operation: null, ...over,
});

let ctx: CommitMenuCtx;
beforeEach(() => {
  ctx = {
    root: "/Users/me/code/proj",
    status: status(),
    restore: null,
    run: vi.fn().mockResolvedValue(ok),
    prompt: vi.fn(),
    confirm: vi.fn(),
    toast: vi.fn(),
    savePatch: vi.fn().mockResolvedValue(undefined),
    copy: vi.fn(),
  };
});

const find = (items: MenuEntry[], label: string) => items.find((i) => i.label === label)!;
const labels = (items: MenuEntry[]) => items.map((i) => (i.separator ? "-" : i.label));

test("items in order, without a restore item by default", () => {
  expect(labels(commitMenu(row, ctx))).toEqual([
    "Checkout this commit",
    "Create branch here…",
    "Create worktree from this commit…",
    "Cherry-pick commit",
    "Revert commit",
    "Reset main to this commit",
    "-",
    "Create patch from commit…",
    "Create tag here…",
    "Create annotated tag here…",
    "-",
    "Copy commit SHA",
  ]);
});

test("restore item only while HEAD is where the op left it, and it runs Restore without streaming", async () => {
  ctx.restore = point;
  const items = commitMenu(row, ctx);
  expect(labels(items).slice(0, 2)).toEqual(["Restore previous state (Reset main)", "-"]);
  find(items, "Restore previous state (Reset main)").action!();
  await vi.waitFor(() => expect(ctx.run).toHaveBeenCalledWith({ kind: "Restore", point }, { stream: false }));

  ctx.status = status({ head: "moved" });
  expect(labels(commitMenu(row, ctx))[0]).toBe("Checkout this commit");
});

test("reset submenu uses the branch name, or HEAD when detached", () => {
  const sub = find(commitMenu(row, ctx), "Reset main to this commit");
  expect(sub.items!.map((i) => i.label)).toEqual(["Soft", "Mixed", "Hard…"]);
  ctx.status = status({ branch: null });
  expect(commitMenu(row, ctx).some((i) => i.label === "Reset HEAD to this commit")).toBe(true);
});

test("soft and mixed reset run directly", () => {
  const sub = find(commitMenu(row, ctx), "Reset main to this commit");
  sub.items![0].action!();
  sub.items![1].action!();
  expect(ctx.run).toHaveBeenNthCalledWith(1, { kind: "Reset", sha: row.sha, mode: "Soft" }, undefined);
  expect(ctx.run).toHaveBeenNthCalledWith(2, { kind: "Reset", sha: row.sha, mode: "Mixed" }, undefined);
});

test("hard reset confirms and runs nothing when declined", async () => {
  const hard = find(commitMenu(row, ctx), "Reset main to this commit").items![2];
  vi.mocked(ctx.confirm).mockResolvedValueOnce(false);
  hard.action!();
  await vi.waitFor(() =>
    expect(ctx.confirm).toHaveBeenCalledWith(`Hard reset main to ${sha7}? Uncommitted changes will be lost.`, expect.any(String)),
  );
  await Promise.resolve();
  expect(ctx.run).not.toHaveBeenCalled();

  vi.mocked(ctx.confirm).mockResolvedValueOnce(true);
  hard.action!();
  await vi.waitFor(() => expect(ctx.run).toHaveBeenCalledWith({ kind: "Reset", sha: row.sha, mode: "Hard" }, undefined));
});

test("checkout, cherry-pick and revert; the last two stream", async () => {
  const items = commitMenu(row, ctx);
  find(items, "Checkout this commit").action!();
  find(items, "Cherry-pick commit").action!();
  find(items, "Revert commit").action!();
  await vi.waitFor(() => expect(ctx.run).toHaveBeenCalledTimes(3));
  expect(ctx.run).toHaveBeenNthCalledWith(1, { kind: "CheckoutDetached", sha: row.sha }, undefined);
  expect(ctx.run).toHaveBeenNthCalledWith(2, { kind: "CherryPick", sha: row.sha }, { stream: true, label: "Cherry-pick" });
  expect(ctx.run).toHaveBeenNthCalledWith(3, { kind: "Revert", sha: row.sha }, { stream: true, label: "Revert" });
});

test("worktree prompt defaults to a sibling folder and the op gets the chosen path and branch", async () => {
  vi.mocked(ctx.prompt).mockResolvedValueOnce({ path: "/Users/me/code/wt", branch: "" });
  find(commitMenu(row, ctx), "Create worktree from this commit…").action!();
  await vi.waitFor(() => expect(ctx.run).toHaveBeenCalled());
  const spec = vi.mocked(ctx.prompt).mock.calls[0][0];
  expect(spec.fields[0]).toMatchObject({ label: "Folder", initial: `/Users/me/code/proj-${sha7}` });
  expect(spec.fields[1]).toMatchObject({ label: "New branch", optional: true });
  expect(ctx.run).toHaveBeenCalledWith(
    { kind: "CreateWorktree", path: "/Users/me/code/wt", sha: row.sha, branch: null },
    undefined,
  );
});

test("annotated tag runs CreateTag with the message; the plain tag has none", async () => {
  vi.mocked(ctx.prompt).mockResolvedValueOnce({ name: "v1", message: "line one\nline two" });
  find(commitMenu(row, ctx), "Create annotated tag here…").action!();
  await vi.waitFor(() =>
    expect(ctx.run).toHaveBeenCalledWith({ kind: "CreateTag", name: "v1", sha: row.sha, message: "line one\nline two" }, undefined),
  );
  expect(vi.mocked(ctx.prompt).mock.calls[0][0].fields[1]).toMatchObject({ multiline: true });

  vi.mocked(ctx.prompt).mockResolvedValueOnce({ name: "v2" });
  find(commitMenu(row, ctx), "Create tag here…").action!();
  await vi.waitFor(() =>
    expect(ctx.run).toHaveBeenCalledWith({ kind: "CreateTag", name: "v2", sha: row.sha, message: null }, undefined),
  );
});

test("create branch uses the shared flow with this commit as the start", async () => {
  vi.mocked(ctx.prompt).mockResolvedValueOnce({ name: "topic", checkout: true });
  find(commitMenu(row, ctx), "Create branch here…").action!();
  await vi.waitFor(() =>
    expect(ctx.run).toHaveBeenCalledWith({ kind: "CreateBranch", name: "topic", start: row.sha, checkout: true }),
  );
});

test("patch and copy call back", () => {
  const items = commitMenu(row, ctx);
  find(items, "Create patch from commit…").action!();
  find(items, "Copy commit SHA").action!();
  expect(ctx.savePatch).toHaveBeenCalledWith(row.sha, row.summary);
  expect(ctx.copy).toHaveBeenCalledWith(row.sha);
});

test("an operation in progress disables everything but patch and copy", () => {
  ctx.status = status({ operation: { kind: "Rebase", step: 1, total: 2, head_name: "x" } });
  ctx.restore = point;
  const items = commitMenu(row, ctx).filter((i) => !i.separator);
  for (const i of items) {
    const alwaysOn = i.label === "Copy commit SHA" || i.label === "Create patch from commit…";
    expect([i.label, i.enabled !== false]).toEqual([i.label, alwaysOn]);
  }
});

test("patch file name: sha7, slug capped at 40", () => {
  expect(patchFileName(row.sha, "Fix: the Thing / more")).toBe(`${sha7}-fix-the-thing-more.patch`);
  const long = patchFileName(row.sha, "a".repeat(100));
  expect(long).toBe(`${sha7}-${"a".repeat(40)}.patch`);
  expect(patchFileName(row.sha, "!!!")).toBe(`${sha7}.patch`);
});

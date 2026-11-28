import { beforeEach, expect, test, vi } from "vitest";
import type { MenuEntry } from "../menu";
import type { OpOutcome } from "../ops/useOps";
import type { RestorePoint, RewriteInfo, WorkingStatus } from "../types";
import { commitMenu, patchFileName, type CommitMenuCtx, type CommitMenuRewrite } from "./commitMenu";
import { fakeRow } from "./testRows";

const row = fakeRow(0xabcdef, { summary: "Fix: the Thing / more" });
const sha7 = row.sha.slice(0, 7);
const ok: OpOutcome = { ok: true, result: { message: null, restore: null, open_path: null, skipped: false } };
const point: RestorePoint = { label: "Reset main", before: "b", after: "h", branch: "refs/heads/main", mode: "Mixed" };

const status = (over: Partial<WorkingStatus> = {}): WorkingStatus => ({
  head: "h", branch: "main", upstream: null, ahead: 0, behind: 0,
  staged: [], unstaged: [], conflicted: [], operation: null, ...over,
});

const clean: RewriteInfo = {
  branch: "main", is_head: false, children: 3,
  edit_blocked: null, move_down_blocked: null, children_blocked: null, onto_blocked: null,
};

let ctx: CommitMenuCtx & CommitMenuRewrite;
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
    info: clean,
    openEditor: vi.fn(),
    details: vi.fn(),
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
    "Rebase main onto this commit",
    "Interactive rebase of the 3 children…",
    "-",
    "Edit commit message…",
    "Drop commit…",
    "Move commit up",
    "Move commit down",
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

const REWRITE = [
  "Rebase main onto this commit",
  "Interactive rebase of the 3 children…",
  "Edit commit message…",
  "Drop commit…",
  "Move commit up",
  "Move commit down",
];
const warnings = (items: MenuEntry[]) => items.filter((i) => i.label.startsWith("⚠"));

test("a clean info enables every rewrite item and shows no warning", () => {
  const items = commitMenu(row, ctx);
  for (const l of REWRITE) expect([l, find(items, l).enabled]).toEqual([l, true]);
  expect(warnings(items)).toEqual([]);
});

test("blocked info disables the items and shows each distinct reason once, disabled", () => {
  const merge = "The range includes a merge commit. Gitlane never flattens merges.";
  ctx.info = {
    ...clean,
    edit_blocked: merge,
    onto_blocked: merge,
    children_blocked: merge,
    move_down_blocked: "This is the oldest commit.",
  };
  const items = commitMenu(row, ctx);
  for (const l of REWRITE) expect([l, find(items, l).enabled]).toEqual([l, false]);
  expect(warnings(items).map((i) => [i.label, i.enabled])).toEqual([
    [`⚠ ${merge}`, false],
    ["⚠ This is the oldest commit.", false],
  ]);
  const at = labels(items);
  expect(at.indexOf("Move commit down") + 1).toBe(at.indexOf(`⚠ ${merge}`));
});

test("one child reads 'child'", () => {
  ctx.info = { ...clean, children: 1 };
  expect(commitMenu(row, ctx).some((i) => i.label === "Interactive rebase of the child…")).toBe(true);
});

test("the head commit cannot move up", () => {
  ctx.info = { ...clean, is_head: true };
  const items = commitMenu(row, ctx);
  expect(find(items, "Move commit up").enabled).toBe(false);
  expect(find(items, "Move commit down").enabled).toBe(true);
  expect(warnings(items).map((i) => i.label)).toEqual(["⚠ This is the newest commit."]);
});

test("detached info disables the rewrite items with its reason", () => {
  const reason = "HEAD is detached. Check out a branch to rewrite its history.";
  ctx.info = { ...clean, branch: null, edit_blocked: reason, move_down_blocked: reason, children_blocked: reason, onto_blocked: reason };
  const items = commitMenu(row, ctx);
  expect(find(items, "Edit commit message…").enabled).toBe(false);
  expect(warnings(items).map((i) => i.label)).toEqual([`⚠ ${reason}`]);
});

test("a failed info query disables the rewrite items with one error line", () => {
  ctx.info = null;
  const items = commitMenu(row, ctx);
  const all = [
    "Rebase main onto this commit",
    "Interactive rebase of the children…",
    "Edit commit message…",
    "Drop commit…",
    "Move commit up",
    "Move commit down",
  ];
  for (const l of all) expect([l, find(items, l).enabled]).toEqual([l, false]);
  expect(warnings(items)).toHaveLength(1);
});

test("zero children reads 'children' without a count", () => {
  ctx.info = { ...clean, children: 0, children_blocked: "No commits after this one." };
  expect(commitMenu(row, ctx).some((i) => i.label === "Interactive rebase of the children…")).toBe(true);
});

test("busy disables every rewrite item", () => {
  ctx.status = status({ operation: { kind: "Rebase", step: 1, total: 2, head_name: "x" } });
  const items = commitMenu(row, ctx);
  for (const l of REWRITE) expect([l, find(items, l).enabled]).toEqual([l, false]);
});

test("edit message runs its flow; a failing query is toasted", async () => {
  vi.mocked(ctx.details).mockRejectedValueOnce("boom");
  find(commitMenu(row, ctx), "Edit commit message…").action!();
  await vi.waitFor(() => expect(ctx.toast).toHaveBeenCalledWith("boom"));
  expect(ctx.details).toHaveBeenCalledWith(row.sha);
});

test("a result's message is toasted unless it carries a restore point (the tracked run toasts that)", async () => {
  vi.mocked(ctx.run).mockResolvedValueOnce({ ok: true, result: { message: "Reset.", restore: point, open_path: null, skipped: false } });
  find(commitMenu(row, ctx), "Reset main to this commit").items![0].action!();
  await vi.waitFor(() => expect(ctx.run).toHaveBeenCalledTimes(1));
  await Promise.resolve();
  expect(ctx.toast).not.toHaveBeenCalled();

  ctx.restore = { ...point, after: "h" };
  vi.mocked(ctx.run).mockResolvedValueOnce({ ok: true, result: { message: "Restored.", restore: null, open_path: null, skipped: false } });
  find(commitMenu(row, ctx), "Restore previous state (Reset main)").action!();
  await vi.waitFor(() => expect(ctx.toast).toHaveBeenCalledWith("Restored."));
});

test("rebase onto this commit runs RebaseOnto with the sha and the checked-out branch", async () => {
  find(commitMenu(row, ctx), "Rebase main onto this commit").action!();
  await vi.waitFor(() =>
    expect(ctx.run).toHaveBeenCalledWith(
      { kind: "RebaseOnto", onto: row.sha, autostash: false, branch: "refs/heads/main" },
      { stream: true, label: "Rebase onto" },
    ),
  );
});

test("a reset that changes nothing says so", async () => {
  find(commitMenu(row, ctx), "Reset main to this commit").items![1].action!();
  await vi.waitFor(() => expect(ctx.toast).toHaveBeenCalledWith(`Nothing to do: reset to ${sha7}.`));
});

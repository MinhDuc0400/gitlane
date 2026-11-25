import { beforeEach, expect, test, vi, type Mock } from "vitest";
import type { Prompt } from "../dialogs/InputDialog";
import type { MenuEntry } from "../menu";
import type { OpOutcome, RunOp } from "../ops/useOps";
import type { LocalBranch, RemoteBranch, StashEntry, TagRef } from "../types";
import {
  checkoutLocal,
  checkoutRemote,
  createBranchFlow,
  localBranchMenu,
  remoteBranchMenu,
  stashMenu,
  tagMenu,
  type RefMenuCtx,
} from "./refMenus";

const ok = (message: string | null = null): OpOutcome => ({
  ok: true,
  result: { message, restore: null, open_path: null, skipped: false },
});
const failed = (error: string): OpOutcome => ({ ok: false, error, cancelled: false });

const head: LocalBranch = { name: "main", full: "refs/heads/main", sha: "a1", upstream: "origin/main", ahead: 0, behind: 0, gone: false, is_head: true };
const other: LocalBranch = { ...head, name: "feature/x", full: "refs/heads/feature/x", sha: "b2", upstream: null, is_head: false };
const remote: RemoteBranch = { name: "origin/feature/x", full: "refs/remotes/origin/feature/x", remote: "origin", sha: "b2" };
const tag: TagRef = { name: "v1", full: "refs/tags/v1", sha: "e5" };
const stash: StashEntry = { index: 1, name: "stash@{1}", sha: "f6", message: "WIP" };

let run: Mock<RunOp>;
let prompt: Mock<Prompt>;
let confirm: Mock<RefMenuCtx["confirm"]>;
let toast: Mock<RefMenuCtx["toast"]>;
let ctx: RefMenuCtx;
beforeEach(() => {
  run = vi.fn<RunOp>(async () => ok());
  prompt = vi.fn<Prompt>();
  confirm = vi.fn(async () => true);
  toast = vi.fn();
  ctx = { run, prompt, confirm, toast };
});

const find = (items: MenuEntry[], label: string) => items.find((i) => i.label === label)!;
/** Fires a menu entry and waits for its async flow. */
const fire = async (items: MenuEntry[], label: string) => {
  find(items, label).action!();
  await new Promise((r) => setTimeout(r, 0));
};

test("local menu: labels and enabled states for HEAD and another branch", () => {
  const h = localBranchMenu(head, ctx);
  expect(h.map((i) => i.label)).toEqual(["Check out", "Create branch here…", "Rename…", "Set upstream…", "Unset upstream", "Delete…"]);
  expect(find(h, "Check out").enabled).toBe(false);
  expect(find(h, "Delete…").enabled).toBe(false);

  const o = localBranchMenu(other, ctx);
  expect(o.map((i) => i.label)).toEqual(["Check out", "Create branch here…", "Rename…", "Set upstream…", "Delete…"]);
  expect(find(o, "Check out").enabled).toBe(true);
  expect(find(o, "Delete…").enabled).toBe(true);
});

test("Check out runs Checkout; checkoutLocal ignores the HEAD branch", async () => {
  await fire(localBranchMenu(other, ctx), "Check out");
  expect(run).toHaveBeenCalledWith({ kind: "Checkout", name: "feature/x" });
  run.mockClear();
  await checkoutLocal(head, ctx);
  expect(run).not.toHaveBeenCalled();
});

test("Create branch here… prompts and runs CreateBranch at the branch's sha", async () => {
  prompt.mockResolvedValueOnce({ name: "topic", checkout: false });
  await fire(localBranchMenu(other, ctx), "Create branch here…");
  expect(prompt).toHaveBeenCalledWith(
    expect.objectContaining({
      fields: [expect.objectContaining({ label: "Branch name" })],
      checkbox: { name: "checkout", label: "Check out", initial: true },
    }),
  );
  expect(run).toHaveBeenCalledWith({ kind: "CreateBranch", name: "topic", start: "b2", checkout: false });
});

test("createBranchFlow with a null start branches from HEAD; cancel runs nothing", async () => {
  prompt.mockResolvedValueOnce({ name: "t", checkout: true });
  await createBranchFlow(ctx, null);
  expect(run).toHaveBeenCalledWith({ kind: "CreateBranch", name: "t", start: null, checkout: true });
  run.mockClear();
  prompt.mockResolvedValueOnce(null);
  await createBranchFlow(ctx, null);
  expect(run).not.toHaveBeenCalled();
});

test("Rename… starts from the current name and runs RenameBranch", async () => {
  prompt.mockResolvedValueOnce({ name: "renamed" });
  await fire(localBranchMenu(other, ctx), "Rename…");
  expect(prompt.mock.calls[0][0].fields[0].initial).toBe("feature/x");
  expect(run).toHaveBeenCalledWith({ kind: "RenameBranch", old: "feature/x", new: "renamed" });
});

test("Set upstream… defaults to the upstream or origin/<name>; Unset upstream clears it", async () => {
  prompt.mockResolvedValue({ upstream: "origin/y" });
  await fire(localBranchMenu(other, ctx), "Set upstream…");
  expect(prompt.mock.calls[0][0].fields[0].initial).toBe("origin/feature/x");
  expect(run).toHaveBeenCalledWith({ kind: "SetUpstream", branch: "feature/x", upstream: "origin/y" });
  await fire(localBranchMenu(head, ctx), "Set upstream…");
  expect(prompt.mock.calls[1][0].fields[0].initial).toBe("origin/main");
  await fire(localBranchMenu(head, ctx), "Unset upstream");
  expect(run).toHaveBeenLastCalledWith({ kind: "SetUpstream", branch: "main", upstream: null });
});

test("Delete… confirms, then deletes without force", async () => {
  await fire(localBranchMenu(other, ctx), "Delete…");
  expect(confirm).toHaveBeenCalledWith("Delete branch feature/x?", expect.any(String));
  expect(run).toHaveBeenCalledTimes(1);
  expect(run).toHaveBeenCalledWith({ kind: "DeleteBranch", name: "feature/x", force: false }, { quietError: true });
});

test("declining the delete confirm runs nothing", async () => {
  confirm.mockResolvedValueOnce(false);
  await fire(localBranchMenu(other, ctx), "Delete…");
  expect(run).not.toHaveBeenCalled();
});

test("an unmerged branch needs a second confirm, then is deleted with force", async () => {
  run.mockResolvedValueOnce(failed("error: the branch 'feature/x' is not fully merged."));
  await fire(localBranchMenu(other, ctx), "Delete…");
  expect(confirm).toHaveBeenLastCalledWith(
    "feature/x is not fully merged. Delete it anyway? Its commits may become unreachable.",
    expect.any(String),
  );
  expect(run).toHaveBeenNthCalledWith(1, { kind: "DeleteBranch", name: "feature/x", force: false }, { quietError: true });
  expect(run).toHaveBeenNthCalledWith(2, { kind: "DeleteBranch", name: "feature/x", force: true });
  expect(toast).not.toHaveBeenCalled();
});

test("declining the second confirm keeps the branch; other errors are shown, not forced", async () => {
  run.mockResolvedValueOnce(failed("not fully merged"));
  confirm.mockResolvedValueOnce(true).mockResolvedValueOnce(false);
  await fire(localBranchMenu(other, ctx), "Delete…");
  expect(run).toHaveBeenCalledTimes(1);

  run.mockClear();
  run.mockResolvedValueOnce(failed("error: cannot delete branch used by worktree"));
  await fire(localBranchMenu(other, ctx), "Delete…");
  expect(run).toHaveBeenCalledTimes(1);
  expect(toast).toHaveBeenCalledWith("error: cannot delete branch used by worktree");
});

test("remote menu: check out and delete with its confirm text", async () => {
  const items = remoteBranchMenu(remote, ctx);
  expect(items.map((i) => i.label)).toEqual(["Check out", "Delete from origin…"]);
  await fire(items, "Check out");
  expect(run).toHaveBeenCalledWith({ kind: "CheckoutRemote", remote: "origin", name: "origin/feature/x" });
  await checkoutRemote(remote, ctx);

  await fire(items, "Delete from origin…");
  expect(confirm).toHaveBeenCalledWith(
    "Delete origin/feature/x from origin? This deletes the branch on the server.",
    expect.any(String),
  );
  expect(run).toHaveBeenLastCalledWith({ kind: "DeleteRemoteBranch", remote: "origin", branch: "feature/x" });
});

test("declining the remote delete runs nothing", async () => {
  confirm.mockResolvedValueOnce(false);
  await fire(remoteBranchMenu(remote, ctx), "Delete from origin…");
  expect(run).not.toHaveBeenCalled();
});

test("tag delete runs only after confirm", async () => {
  confirm.mockResolvedValueOnce(false);
  await fire(tagMenu(tag, ctx), "Delete tag…");
  expect(run).not.toHaveBeenCalled();
  await fire(tagMenu(tag, ctx), "Delete tag…");
  expect(run).toHaveBeenCalledWith({ kind: "DeleteTag", name: "v1" });
});

test("stash Apply and Pop use the sha; Drop runs only after confirm", async () => {
  const items = stashMenu(stash, ctx);
  expect(items.map((i) => i.label)).toEqual(["Apply", "Pop", "Drop…"]);
  await fire(items, "Apply");
  expect(run).toHaveBeenLastCalledWith({ kind: "StashApply", sha: "f6" });
  await fire(items, "Pop");
  expect(run).toHaveBeenLastCalledWith({ kind: "StashPop", sha: "f6" });
  run.mockClear();

  confirm.mockResolvedValueOnce(false);
  await fire(items, "Drop…");
  expect(run).not.toHaveBeenCalled();
  await fire(items, "Drop…");
  expect(confirm).toHaveBeenLastCalledWith("Drop stash@{1}? This can't be undone.", expect.any(String));
  expect(run).toHaveBeenCalledWith({ kind: "StashDrop", sha: "f6" });
});

test("a success message becomes a toast", async () => {
  run.mockResolvedValueOnce(ok("Switched to branch 'feature/x'"));
  await checkoutLocal(other, ctx);
  expect(toast).toHaveBeenCalledWith("Switched to branch 'feature/x'");
});

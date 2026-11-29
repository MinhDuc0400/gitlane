import { beforeEach, expect, test, vi } from "vitest";
import { fakeRow } from "../graph/testRows";
import type { CommitMenuCtx } from "../graph/commitMenu";
import type { OpOutcome } from "../ops/useOps";
import type { RebasePlan, RewriteInfo, WipFile, WorkingStatus } from "../types";

vi.mock("../api", () => ({ rebasePlan: vi.fn() }));

import * as api from "../api";
import { askAutostash, dropFlow, editMessageFlow, interactiveFlow, moveFlow, rebaseOntoFlow, type RewriteCtx } from "./flows";

const row = fakeRow(0xabcdef, { summary: "Fix thing" });
const ok: OpOutcome = { ok: true, result: { message: "Done.", restore: null, open_path: null, skipped: false } };
const info: RewriteInfo = {
  branch: "main", is_head: false, children: 2,
  edit_blocked: null, move_down_blocked: null, children_blocked: null, onto_blocked: null,
};
const file = (status: WipFile["status"]): WipFile => ({ path: "a", old_path: null, status });
const status = (over: Partial<WorkingStatus> = {}): WorkingStatus => ({
  head: "h", branch: "main", upstream: null, ahead: 0, behind: 0,
  staged: [], unstaged: [], conflicted: [], operation: null, ...over,
});

let ctx: RewriteCtx;
beforeEach(() => {
  vi.mocked(api.rebasePlan).mockReset();
  ctx = {
    root: "/r",
    status: status(),
    restore: null,
    run: vi.fn().mockResolvedValue(ok),
    prompt: vi.fn(),
    confirm: vi.fn().mockResolvedValue(true),
    toast: vi.fn(),
    savePatch: vi.fn(),
    copy: vi.fn(),
    info,
    openEditor: vi.fn(),
    details: vi.fn().mockResolvedValue({ message: "Fix thing\n\nbody\n" }),
  } as RewriteCtx & CommitMenuCtx;
});

test("ask_autostash_clean_dirty_cancel", async () => {
  const confirm = vi.fn().mockResolvedValue(true);
  expect(await askAutostash(null, confirm)).toBe(false);
  expect(await askAutostash(status(), confirm)).toBe(false);
  // Untracked files do not count.
  expect(await askAutostash(status({ unstaged: [file("Untracked")] }), confirm)).toBe(false);
  expect(confirm).not.toHaveBeenCalled();

  expect(await askAutostash(status({ unstaged: [file("Modified")] }), confirm)).toBe(true);
  expect(confirm).toHaveBeenCalledWith(
    "You have uncommitted changes. Stash them during the rebase and re-apply them after?",
    "Stash and continue",
  );
  expect(await askAutostash(status({ staged: [file("Added")] }), confirm)).toBe(true);
  expect(await askAutostash(status({ conflicted: [file("Modified")] }), confirm)).toBe(true);

  confirm.mockResolvedValue(false);
  expect(await askAutostash(status({ unstaged: [file("Modified")] }), confirm)).toBeNull();
});

test("edit_message_runs_reword_with_prefilled_message", async () => {
  vi.mocked(ctx.prompt).mockResolvedValue({ message: "New subject\n\nbody" });
  await editMessageFlow(row, ctx);
  expect(ctx.details).toHaveBeenCalledWith(row.sha);
  expect(ctx.prompt).toHaveBeenCalledWith({
    title: "Edit commit message",
    fields: [{ name: "message", label: "Message", initial: "Fix thing\n\nbody\n", multiline: true }],
    okLabel: "Edit",
  });
  expect(ctx.run).toHaveBeenCalledWith(
    { kind: "EditCommit", sha: row.sha, edit: { type: "Reword", message: "New subject\n\nbody" }, autostash: false },
    { stream: true, label: "Edit message" },
  );
  expect(ctx.toast).toHaveBeenCalledWith("Done.");
});

test("edit_message_unchanged_does_nothing", async () => {
  vi.mocked(ctx.prompt).mockResolvedValue({ message: "Fix thing\n\nbody" });
  await editMessageFlow(row, ctx);
  vi.mocked(ctx.prompt).mockResolvedValue({ message: "" });
  await editMessageFlow(row, ctx);
  vi.mocked(ctx.prompt).mockResolvedValue(null);
  await editMessageFlow(row, ctx);
  expect(ctx.run).not.toHaveBeenCalled();
});

test("drop_confirms_then_runs", async () => {
  vi.mocked(ctx.confirm).mockResolvedValueOnce(false);
  await dropFlow(row, ctx);
  expect(ctx.run).not.toHaveBeenCalled();

  await dropFlow(row, ctx);
  expect(ctx.confirm).toHaveBeenLastCalledWith(
    `Drop ${row.sha.slice(0, 7)} "Fix thing" from main? You can restore the previous state afterwards.`,
    "Drop",
  );
  expect(ctx.run).toHaveBeenCalledWith(
    { kind: "EditCommit", sha: row.sha, edit: { type: "Drop" }, autostash: false },
    { stream: true, label: "Drop commit" },
  );
});

test("move_sends_direction_and_autostash", async () => {
  ctx.status = status({ unstaged: [file("Modified")] });
  await moveFlow(row, "MoveUp", ctx);
  expect(ctx.run).toHaveBeenCalledWith(
    { kind: "EditCommit", sha: row.sha, edit: { type: "MoveUp" }, autostash: true },
    { stream: true, label: "Move commit" },
  );
  vi.mocked(ctx.run).mockClear();
  ctx.status = status();
  await moveFlow(row, "MoveDown", ctx);
  expect(ctx.run).toHaveBeenCalledWith(
    { kind: "EditCommit", sha: row.sha, edit: { type: "MoveDown" }, autostash: false },
    { stream: true, label: "Move commit" },
  );
});

const plan: RebasePlan = { base: row.sha, head: "h".repeat(40), branch: "main", commits: [] };

test("interactive_opens_editor_and_runs_rebase", async () => {
  vi.mocked(api.rebasePlan).mockResolvedValue(plan);
  const todo = [{ sha: "a".repeat(40), action: "Reword" as const, message: "x" }];
  vi.mocked(ctx.openEditor).mockResolvedValue(todo);
  await interactiveFlow(row, ctx);
  expect(api.rebasePlan).toHaveBeenCalledWith("/r", row.sha);
  expect(ctx.run).toHaveBeenCalledWith(
    { kind: "Rebase", base: plan.base, head: plan.head, todo, autostash: false },
    { stream: true, label: "Rebase" },
  );

  vi.mocked(ctx.run).mockClear();
  vi.mocked(ctx.openEditor).mockResolvedValue(null);
  await interactiveFlow(row, ctx);
  expect(ctx.run).not.toHaveBeenCalled();
});

test("interactive_with_drops_confirms", async () => {
  vi.mocked(api.rebasePlan).mockResolvedValue(plan);
  const todo = [
    { sha: "a".repeat(40), action: "Drop" as const, message: null },
    { sha: "b".repeat(40), action: "Drop" as const, message: null },
  ];
  vi.mocked(ctx.openEditor).mockResolvedValue(todo);
  vi.mocked(ctx.confirm).mockResolvedValueOnce(false);
  await interactiveFlow(row, ctx);
  expect(ctx.confirm).toHaveBeenCalledWith("Drop 2 commits from main?", "Drop and rebase");
  expect(ctx.run).not.toHaveBeenCalled();

  await interactiveFlow(row, ctx);
  expect(ctx.run).toHaveBeenCalledTimes(1);
});

test("a result with a restore point leaves its toast to the tracked run", async () => {
  const point = { label: "move commit", before: "b", after: "a", branch: "refs/heads/main", mode: "Keep" as const };
  vi.mocked(ctx.run).mockResolvedValue({ ok: true, result: { message: "Moved.", restore: point, open_path: null, skipped: false } });
  await moveFlow(row, "MoveUp", ctx);
  expect(ctx.run).toHaveBeenCalled();
  expect(ctx.toast).not.toHaveBeenCalled();
});

test("rebase_onto_sends_the_expected_branch", async () => {
  await rebaseOntoFlow("origin/main", ctx);
  expect(ctx.run).toHaveBeenCalledWith(
    { kind: "RebaseOnto", onto: "origin/main", autostash: false, branch: "refs/heads/main" },
    { stream: true, label: "Rebase onto" },
  );
  vi.mocked(ctx.run).mockClear();
  ctx.status = null;
  await rebaseOntoFlow("origin/main", ctx);
  expect(ctx.run).toHaveBeenCalledWith(
    { kind: "RebaseOnto", onto: "origin/main", autostash: false, branch: null },
    { stream: true, label: "Rebase onto" },
  );
});

test("edit_message_of_only_comment_lines_is_sent_to_the_core", async () => {
  vi.mocked(ctx.prompt).mockResolvedValue({ message: "# note" });
  await editMessageFlow(row, ctx);
  expect(ctx.run).toHaveBeenCalledWith(
    { kind: "EditCommit", sha: row.sha, edit: { type: "Reword", message: "# note" }, autostash: false },
    { stream: true, label: "Edit message" },
  );
  expect(ctx.toast).not.toHaveBeenCalledWith("A commit message can't be empty.");
  // An empty message still does nothing.
  vi.mocked(ctx.run).mockClear();
  vi.mocked(ctx.prompt).mockResolvedValue({ message: "" });
  await editMessageFlow(row, ctx);
  expect(ctx.run).not.toHaveBeenCalled();
});

test("a rebase onto that changes nothing says so", async () => {
  vi.mocked(ctx.run).mockResolvedValueOnce({ ok: true, result: { message: null, restore: null, open_path: null, skipped: false } });
  await rebaseOntoFlow("origin/main", ctx);
  expect(ctx.toast).toHaveBeenCalledWith("Nothing to do: rebase onto origin/main.");
});

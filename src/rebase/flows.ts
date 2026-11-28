import { rebasePlan } from "../api";
import type { CommitMenuCtx } from "../graph/commitMenu";
import type { CommitDetails, GraphRow, Op, RewriteInfo, TodoItem, WorkingStatus } from "../types";
import { noteText } from "../ops/useOps";
import type { OpenRebaseEditor } from "./RebaseEditor";
import { EMPTY_MSG, onlyComments } from "./todo";

export type Confirm = (message: string, okLabel: string) => Promise<boolean>;

export interface RewriteCtx extends CommitMenuCtx {
  info: RewriteInfo;
  openEditor: OpenRebaseEditor;
  details: (sha: string) => Promise<CommitDetails>;
}

/** Only tracked changes need stashing: untracked files never block a rebase. */
const hasTrackedChanges = (s: WorkingStatus) =>
  s.staged.length > 0 || s.conflicted.length > 0 || s.unstaged.some((f) => f.status !== "Untracked");

/** null = cancelled; false = clean; true = run with autostash (after the user agreed). */
export async function askAutostash(status: WorkingStatus | null, confirm: Confirm): Promise<boolean | null> {
  if (!status || !hasTrackedChanges(status)) return false;
  const ok = await confirm(
    "You have uncommitted changes. Stash them during the rebase and re-apply them after?",
    "Stash and continue",
  );
  return ok ? true : null;
}

type Ctx = Pick<RewriteCtx, "status" | "run" | "confirm" | "toast">;

async function runRewrite(ctx: Ctx, op: Op, label: string, what?: string) {
  const text = noteText(await ctx.run(op, { stream: true, label }), what);
  if (text) ctx.toast(text);
}

/** The full ref of the checked-out branch, for the core to check HEAD is still there; null when unknown. */
export const expectedBranch = (status: WorkingStatus | null) => (status?.branch ? `refs/heads/${status.branch}` : null);

export async function editMessageFlow(row: GraphRow, ctx: RewriteCtx): Promise<void> {
  const details = await ctx.details(row.sha);
  const v = await ctx.prompt({
    title: "Edit commit message",
    fields: [{ name: "message", label: "Message", initial: details.message, multiline: true }],
    okLabel: "Edit",
  });
  if (!v) return;
  const message = v.message as string;
  if (message === "" || message === details.message.trim()) return;
  // git drops `#` lines; a message of nothing else would stop the rebase.
  if (onlyComments(message)) {
    ctx.toast(EMPTY_MSG);
    return;
  }
  const autostash = await askAutostash(ctx.status, ctx.confirm);
  if (autostash === null) return;
  await runRewrite(ctx, { kind: "EditCommit", sha: row.sha, edit: { type: "Reword", message }, autostash }, "Edit message");
}

export async function dropFlow(row: GraphRow, ctx: RewriteCtx): Promise<void> {
  const branch = ctx.info.branch ?? "HEAD";
  const ok = await ctx.confirm(
    `Drop ${row.sha.slice(0, 7)} "${row.summary}" from ${branch}? You can restore the previous state afterwards.`,
    "Drop",
  );
  if (!ok) return;
  const autostash = await askAutostash(ctx.status, ctx.confirm);
  if (autostash === null) return;
  await runRewrite(ctx, { kind: "EditCommit", sha: row.sha, edit: { type: "Drop" }, autostash }, "Drop commit");
}

export async function moveFlow(row: GraphRow, dir: "MoveUp" | "MoveDown", ctx: RewriteCtx): Promise<void> {
  const autostash = await askAutostash(ctx.status, ctx.confirm);
  if (autostash === null) return;
  await runRewrite(ctx, { kind: "EditCommit", sha: row.sha, edit: { type: dir }, autostash }, "Move commit");
}

export async function rebaseOntoFlow(onto: string, ctx: Ctx): Promise<void> {
  const autostash = await askAutostash(ctx.status, ctx.confirm);
  if (autostash === null) return;
  await runRewrite(ctx, { kind: "RebaseOnto", onto, autostash, branch: expectedBranch(ctx.status) }, "Rebase onto", `rebase onto ${onto}`);
}

/** Rebases the first-parent commits after `row` (the base) through the editor. */
export async function interactiveFlow(row: GraphRow, ctx: RewriteCtx): Promise<void> {
  const plan = await rebasePlan(ctx.root, row.sha);
  const todo: TodoItem[] | null = await ctx.openEditor(plan);
  if (!todo) return;
  const drops = todo.filter((t) => t.action === "Drop").length;
  if (drops > 0) {
    const ok = await ctx.confirm(
      `Drop ${drops} ${drops === 1 ? "commit" : "commits"} from ${plan.branch}?`,
      "Drop and rebase",
    );
    if (!ok) return;
  }
  const autostash = await askAutostash(ctx.status, ctx.confirm);
  if (autostash === null) return;
  await runRewrite(ctx, { kind: "Rebase", base: plan.base, head: plan.head, todo, autostash }, "Rebase");
}

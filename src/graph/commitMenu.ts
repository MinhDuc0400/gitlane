import type { Prompt } from "../dialogs/InputDialog";
import type { MenuEntry } from "../menu";
import type { OpOutcome, RunOp, RunOpts } from "../ops/useOps";
import { createBranchFlow } from "../sidebar/refMenus";
import type { GraphRow, Op, ResetMode, RestorePoint, WorkingStatus } from "../types";

export interface CommitMenuCtx {
  root: string;
  status: WorkingStatus | null;
  restore: RestorePoint | null;
  run: RunOp;
  prompt: Prompt;
  confirm: (message: string, okLabel: string) => Promise<boolean>;
  toast: (text: string) => void;
  savePatch: (sha: string, summary: string) => Promise<void>;
  copy: (text: string) => void;
}

/** `<sha7>-<summary slug, max 40>.patch` */
export function patchFileName(sha: string, summary: string): string {
  const slug = summary
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+/, "")
    .slice(0, 40)
    .replace(/-+$/, "");
  return `${sha.slice(0, 7)}${slug ? `-${slug}` : ""}.patch`;
}

const trimSlash = (p: string) => p.replace(/\/+$/, "");
const baseName = (p: string) => trimSlash(p).split("/").pop() ?? "";
const parentDir = (p: string) => trimSlash(p).split("/").slice(0, -1).join("/") || "/";

/** The menu for one graph row (right-click). */
export function commitMenu(row: GraphRow, ctx: CommitMenuCtx): MenuEntry[] {
  const sha7 = row.sha.slice(0, 7);
  const busy = ctx.status?.operation != null;
  const target = ctx.status?.branch ?? "HEAD";

  const runNote = async (op: Op, opts?: RunOpts): Promise<OpOutcome> => {
    const out = await ctx.run(op, opts);
    if (out.ok && out.result.message) ctx.toast(out.result.message);
    return out;
  };
  const reset = (mode: ResetMode): (() => void) => () => void runNote({ kind: "Reset", sha: row.sha, mode });
  const act = (label: string, fn: () => void | Promise<unknown>): MenuEntry => ({
    label,
    enabled: !busy,
    action: () => void fn(),
  });

  const entries: MenuEntry[] = [];
  const restore = ctx.restore;
  if (restore && ctx.status?.head === restore.after) {
    entries.push(
      act(`Restore previous state (${restore.label})`, () => runNote({ kind: "Restore", point: restore }, { stream: false })),
      { label: "", separator: true },
    );
  }

  entries.push(
    act("Checkout this commit", () => runNote({ kind: "CheckoutDetached", sha: row.sha })),
    act("Create branch here…", () => createBranchFlow(ctx, row.sha)),
    act("Create worktree from this commit…", async () => {
      const v = await ctx.prompt({
        title: "Create worktree",
        fields: [
          { name: "path", label: "Folder", initial: `${parentDir(ctx.root)}/${baseName(ctx.root)}-${sha7}` },
          { name: "branch", label: "New branch", optional: true },
        ],
        okLabel: "Create",
      });
      if (!v) return;
      const branch = (v.branch as string) || null;
      await runNote({ kind: "CreateWorktree", path: v.path as string, sha: row.sha, branch });
    }),
    act("Cherry-pick commit", () =>
      runNote({ kind: "CherryPick", sha: row.sha }, { stream: true, label: "Cherry-pick" }),
    ),
    act("Revert commit", () => runNote({ kind: "Revert", sha: row.sha }, { stream: true, label: "Revert" })),
    {
      label: `Reset ${target} to this commit`,
      enabled: !busy,
      items: [
        { label: "Soft", action: reset("Soft") },
        { label: "Mixed", action: reset("Mixed") },
        {
          label: "Hard…",
          action: () =>
            void (async () => {
              if (await ctx.confirm(`Hard reset ${target} to ${sha7}? Uncommitted changes will be lost.`, "Hard reset")) {
                await runNote({ kind: "Reset", sha: row.sha, mode: "Hard" });
              }
            })(),
        },
      ],
    },
    { label: "", separator: true },
    { label: "Create patch from commit…", action: () => void ctx.savePatch(row.sha, row.summary) },
    act("Create tag here…", async () => {
      const v = await ctx.prompt({
        title: "Create tag",
        fields: [{ name: "name", label: "Tag name" }],
        okLabel: "Create",
      });
      if (v) await runNote({ kind: "CreateTag", name: v.name as string, sha: row.sha, message: null });
    }),
    act("Create annotated tag here…", async () => {
      const v = await ctx.prompt({
        title: "Create annotated tag",
        fields: [
          { name: "name", label: "Tag name" },
          { name: "message", label: "Message", multiline: true },
        ],
        okLabel: "Create",
      });
      if (v) await runNote({ kind: "CreateTag", name: v.name as string, sha: row.sha, message: v.message as string });
    }),
    { label: "", separator: true },
    { label: "Copy commit SHA", action: () => ctx.copy(row.sha) },
  );
  return entries;
}

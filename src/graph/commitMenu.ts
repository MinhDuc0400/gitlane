import type { Prompt } from "../dialogs/InputDialog";
import type { MenuEntry } from "../menu";
import { noteText, type OpOutcome, type RunOp, type RunOpts } from "../ops/useOps";
import { dropFlow, editMessageFlow, interactiveFlow, moveFlow, rebaseOntoFlow, type RewriteCtx } from "../rebase/flows";
import type { OpenRebaseEditor } from "../rebase/RebaseEditor";
import { createBranchFlow } from "../sidebar/refMenus";
import type { CommitDetails, GraphRow, Op, ResetMode, RestorePoint, RewriteInfo, WorkingStatus } from "../types";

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

/** What the history-rewriting items need; `info` is null when the query for it failed. */
export interface CommitMenuRewrite {
  info: RewriteInfo | null;
  openEditor: OpenRebaseEditor;
  details: (sha: string) => Promise<CommitDetails>;
}

const NEWEST = "This is the newest commit.";
const INFO_FAILED = "Could not check whether this commit's history can be rewritten.";
const errorText = (e: unknown) => (typeof e === "string" ? e : e instanceof Error ? e.message : String(e));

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

const warning = (reason: string): MenuEntry => ({ label: `⚠ ${reason}`, enabled: false });

const trimSlash = (p: string) => p.replace(/\/+$/, "");
const baseName = (p: string) => trimSlash(p).split("/").pop() ?? "";
const parentDir = (p: string) => trimSlash(p).split("/").slice(0, -1).join("/") || "/";

/** The menu for one graph row (right-click). */
export function commitMenu(row: GraphRow, ctx: CommitMenuCtx & CommitMenuRewrite): MenuEntry[] {
  const sha7 = row.sha.slice(0, 7);
  const busy = ctx.status?.operation != null;
  const target = ctx.status?.branch ?? "HEAD";

  const runNote = async (op: Op, opts?: RunOpts, what?: string): Promise<OpOutcome> => {
    const out = await ctx.run(op, opts);
    const text = noteText(out, what);
    if (text) ctx.toast(text);
    return out;
  };
  const reset = (mode: ResetMode): (() => void) => () => void runNote({ kind: "Reset", sha: row.sha, mode }, undefined, `reset to ${sha7}`);
  const act = (label: string, fn: () => void | Promise<unknown>): MenuEntry => ({
    label,
    enabled: !busy,
    action: () => void fn(),
  });

  // Rewrites: each item is blocked by the core's reason (shown as given), by a failed query, or by `busy`.
  const info = ctx.info;
  const rewrite = (label: string, blocked: string | null, fn: (c: RewriteCtx) => Promise<void>): MenuEntry => ({
    label,
    enabled: !busy && info !== null && blocked === null,
    action: () =>
      void (async () => {
        try {
          if (info) await fn({ ...ctx, info });
        } catch (e) {
          ctx.toast(errorText(e));
        }
      })(),
  });
  const rewriteEntries = (): MenuEntry[] => {
    if (!info) {
      const blocked = INFO_FAILED;
      return [
        rewrite(`Rebase ${ctx.status?.branch ?? "HEAD"} onto this commit`, blocked, async () => {}),
        rewrite("Interactive rebase of the children…", blocked, async () => {}),
        { label: "", separator: true },
        rewrite("Edit commit message…", blocked, async () => {}),
        rewrite("Drop commit…", blocked, async () => {}),
        rewrite("Move commit up", blocked, async () => {}),
        rewrite("Move commit down", blocked, async () => {}),
        warning(INFO_FAILED),
      ];
    }
    const branch = info.branch ?? "HEAD";
    const n = info.children;
    const upBlocked = info.edit_blocked ?? (info.is_head ? NEWEST : null);
    const items = [
      rewrite(`Rebase ${branch} onto this commit`, info.onto_blocked, (c) => rebaseOntoFlow(row.sha, c)),
      rewrite(`Interactive rebase of the ${n === 1 ? "child" : n === 0 ? "children" : `${n} children`}…`, info.children_blocked, (c) => interactiveFlow(row, c)),
    ];
    const group = [
      rewrite("Edit commit message…", info.edit_blocked, (c) => editMessageFlow(row, c)),
      rewrite("Drop commit…", info.edit_blocked, (c) => dropFlow(row, c)),
      rewrite("Move commit up", upBlocked, (c) => moveFlow(row, "MoveUp", c)),
      rewrite("Move commit down", info.move_down_blocked, (c) => moveFlow(row, "MoveDown", c)),
    ];
    const reasons = [info.onto_blocked, info.children_blocked, info.edit_blocked, upBlocked, info.move_down_blocked];
    const lines = [...new Set(reasons.filter((r): r is string => r !== null))].map(warning);
    return [...items, { label: "", separator: true }, ...group, ...lines];
  };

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
    ...rewriteEntries(),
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
                await runNote({ kind: "Reset", sha: row.sha, mode: "Hard" }, undefined, `reset to ${sha7}`);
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

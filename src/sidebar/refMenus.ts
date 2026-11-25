import type { Prompt } from "../dialogs/InputDialog";
import type { MenuEntry } from "../menu";
import { noteText, type OpOutcome, type RunOp } from "../ops/useOps";
import type { LocalBranch, Op, RemoteBranch, StashEntry, TagRef } from "../types";

export interface RefMenuCtx {
  run: RunOp;
  prompt: Prompt;
  confirm: (message: string, okLabel: string) => Promise<boolean>;
  toast: (text: string) => void;
}

/** Runs `op`; git's success message, if any, becomes a toast. Failures reach the error banner. */
async function runAndNote(ctx: RefMenuCtx, op: Op): Promise<OpOutcome> {
  const out = await ctx.run(op);
  const text = noteText(out);
  if (text) ctx.toast(text);
  return out;
}

/**
 * The one create-branch prompt (a name and a `Check out` box, checked by default) and the
 * `CreateBranch` it runs. `start` is a commit sha, or null for HEAD. Used by the branch and commit
 * menus and by the toolbar's Branch button.
 */
export async function createBranchFlow(ctx: RefMenuCtx, start: string | null): Promise<void> {
  const v = await ctx.prompt({
    title: "Create branch",
    fields: [{ name: "name", label: "Branch name" }],
    checkbox: { name: "checkout", label: "Check out", initial: true },
    okLabel: "Create",
  });
  if (!v) return;
  await runAndNote(ctx, { kind: "CreateBranch", name: v.name as string, start, checkout: v.checkout === true });
}

export async function checkoutLocal(b: LocalBranch, ctx: RefMenuCtx): Promise<void> {
  if (b.is_head) return;
  await runAndNote(ctx, { kind: "Checkout", name: b.name });
}

export async function checkoutRemote(b: RemoteBranch, ctx: RefMenuCtx): Promise<void> {
  await runAndNote(ctx, { kind: "CheckoutRemote", remote: b.remote, name: b.name });
}

async function deleteLocal(b: LocalBranch, ctx: RefMenuCtx): Promise<void> {
  if (!(await ctx.confirm(`Delete branch ${b.name}?`, "Delete"))) return;
  const first = await ctx.run({ kind: "DeleteBranch", name: b.name, force: false }, { quietError: true });
  if (first.ok || first.cancelled) return;
  if (!first.error.includes("not fully merged")) {
    ctx.toast(first.error);
    return;
  }
  const again = await ctx.confirm(
    `${b.name} is not fully merged. Delete it anyway? Its commits may become unreachable.`,
    "Delete anyway",
  );
  if (again) await ctx.run({ kind: "DeleteBranch", name: b.name, force: true });
}

export function localBranchMenu(b: LocalBranch, ctx: RefMenuCtx): MenuEntry[] {
  const entries: MenuEntry[] = [
    { label: "Check out", enabled: !b.is_head, action: () => void checkoutLocal(b, ctx) },
    { label: "Create branch here…", action: () => void createBranchFlow(ctx, b.sha) },
    {
      label: "Rename…",
      action: () =>
        void (async () => {
          const v = await ctx.prompt({
            title: `Rename ${b.name}`,
            fields: [{ name: "name", label: "New name", initial: b.name }],
            okLabel: "Rename",
          });
          if (v && v.name !== b.name) await runAndNote(ctx, { kind: "RenameBranch", old: b.name, new: v.name as string });
        })(),
    },
    {
      label: "Set upstream…",
      action: () =>
        void (async () => {
          const v = await ctx.prompt({
            title: `Set upstream for ${b.name}`,
            fields: [{ name: "upstream", label: "Upstream", initial: b.upstream ?? `origin/${b.name}` }],
            okLabel: "Set upstream",
          });
          if (v) await runAndNote(ctx, { kind: "SetUpstream", branch: b.name, upstream: v.upstream as string });
        })(),
    },
  ];
  if (b.upstream) {
    entries.push({
      label: "Unset upstream",
      action: () => void runAndNote(ctx, { kind: "SetUpstream", branch: b.name, upstream: null }),
    });
  }
  entries.push({ label: "Delete…", enabled: !b.is_head, action: () => void deleteLocal(b, ctx) });
  return entries;
}

export function remoteBranchMenu(b: RemoteBranch, ctx: RefMenuCtx): MenuEntry[] {
  return [
    { label: "Check out", action: () => void checkoutRemote(b, ctx) },
    {
      label: `Delete from ${b.remote}…`,
      action: () =>
        void (async () => {
          const ok = await ctx.confirm(
            `Delete ${b.name} from ${b.remote}? This deletes the branch on the server.`,
            "Delete",
          );
          if (ok) {
            await runAndNote(ctx, {
              kind: "DeleteRemoteBranch",
              remote: b.remote,
              branch: b.name.slice(b.remote.length + 1),
            });
          }
        })(),
    },
  ];
}

export function tagMenu(t: TagRef, ctx: RefMenuCtx): MenuEntry[] {
  return [
    {
      label: "Delete tag…",
      action: () =>
        void (async () => {
          if (await ctx.confirm(`Delete tag ${t.name}?`, "Delete")) await runAndNote(ctx, { kind: "DeleteTag", name: t.name });
        })(),
    },
  ];
}

export function stashMenu(s: StashEntry, ctx: RefMenuCtx): MenuEntry[] {
  return [
    { label: "Apply", action: () => void runAndNote(ctx, { kind: "StashApply", sha: s.sha }) },
    { label: "Pop", action: () => void runAndNote(ctx, { kind: "StashPop", sha: s.sha }) },
    {
      label: "Drop…",
      action: () =>
        void (async () => {
          if (await ctx.confirm(`Drop ${s.name}? This can't be undone.`, "Drop")) {
            await runAndNote(ctx, { kind: "StashDrop", sha: s.sha });
          }
        })(),
    },
  ];
}

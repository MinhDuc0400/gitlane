import type { MenuEntry } from "../menu";
import { noteText } from "../ops/useOps";
import { rebaseOntoFlow } from "../rebase/flows";
import type { WorkingStatus } from "../types";
import type { RefMenuCtx } from "./refMenus";

/** A branch row being dragged or dropped on: "feature" (local) or "origin/feature" (remote-tracking). */
export interface DragRef {
  name: string;
  local: boolean;
}

/** What dropping `source` onto `target` offers, given the checked-out branch `current` (null if detached). */
export function dropMenu(
  source: DragRef,
  target: DragRef,
  current: string | null,
  ctx: RefMenuCtx & { status: WorkingStatus | null },
): MenuEntry[] {
  const busy = ctx.status?.operation != null;
  if (current !== null && target.local && target.name === current) {
    return [
      {
        label: `Merge ${source.name} into ${current}`,
        enabled: !busy,
        action: () =>
          void (async () => {
            const op = { kind: "Merge", name: source.name, branch: `refs/heads/${current}` } as const;
            const text = noteText(await ctx.run(op, { stream: true, label: "Merge" }), `merge of ${source.name}`);
            if (text) ctx.toast(text);
          })(),
      },
    ];
  }
  if (current !== null && source.local && source.name === current) {
    return [
      {
        label: `Rebase ${current} onto ${target.name}`,
        enabled: !busy,
        action: () => void rebaseOntoFlow(target.name, ctx),
      },
    ];
  }
  return [{ label: `Check out ${source.name} or ${target.name} first.`, enabled: false }];
}

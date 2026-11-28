import { confirmAction } from "../dialogs/confirm";
import type { Operation } from "../types";
import { OPERATION_LABEL, operationTitle } from "./operationLabels";

interface Props {
  op: Operation;
  conflicted: number;
  busy: boolean;
  onContinue: () => void;
  onSkip: () => void;
  onAbort: () => void;
  /** Opens the conflict editor on the first conflicted file. */
  onResolve?: () => void;
}

function title(op: Operation): string {
  let t = `${operationTitle(op.kind)} in progress`;
  if (op.kind === "Rebase") {
    if (op.step !== null && op.total !== null) t += ` (step ${op.step} of ${op.total})`;
    if (op.head_name) t += ` on ${op.head_name}`;
  }
  return t;
}

/** Shown under the toolbar while a merge, rebase, cherry-pick or revert is in progress. */
export function OperationBanner({ op, conflicted, busy, onContinue, onSkip, onAbort, onResolve }: Props) {
  const abort = async () => {
    if (await confirmAction(`Abort the ${OPERATION_LABEL[op.kind]}? Its changes so far are undone.`, "Abort")) onAbort();
  };
  // --skip drops the current commit and whatever conflict resolution was staged for it.
  const skip = async () => {
    if (await confirmAction("Skip this commit? Its changes and any conflict resolution you made are discarded.", "Skip"))
      onSkip();
  };
  return (
    <div className="op-banner" role="region" aria-label="Operation in progress">
      <div className="op-banner-text">
        <strong>{title(op)}</strong>
        {conflicted > 0 && <span>{`${conflicted} conflicted ${conflicted === 1 ? "file" : "files"}`}</span>}
      </div>
      <div className="op-banner-actions">
        {conflicted > 0 && onResolve && <button onClick={onResolve}>Resolve…</button>}
        <button disabled={busy} onClick={onContinue}>
          Continue
        </button>
        {op.kind !== "Merge" && (
          <button disabled={busy} onClick={() => void skip()}>
            Skip…
          </button>
        )}
        <button disabled={busy} onClick={() => void abort()}>
          Abort…
        </button>
      </div>
    </div>
  );
}

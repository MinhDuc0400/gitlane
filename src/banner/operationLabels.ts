import type { OperationKind } from "../types";

/** How each in-progress operation is named in prose (never the enum name lowercased: "cherrypick"). */
export const OPERATION_LABEL: Record<OperationKind, string> = {
  Merge: "merge",
  Rebase: "rebase",
  CherryPick: "cherry-pick",
  Revert: "revert",
};

export const operationTitle = (kind: OperationKind): string => {
  const l = OPERATION_LABEL[kind];
  return l[0].toUpperCase() + l.slice(1);
};

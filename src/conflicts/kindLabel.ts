import type { ConflictKind } from "../types";

/** What each kind of conflict is called in the UI. */
export const KIND_LABEL: Record<ConflictKind, string> = {
  BothModified: "Both modified",
  BothAdded: "Both added",
  BothDeleted: "Both deleted",
  ModifiedByUsDeletedByThem: "Modified by us, deleted by them",
  DeletedByUsModifiedByThem: "Deleted by us, modified by them",
  AddedByUs: "Added by us",
  AddedByThem: "Added by them",
  Submodule: "Submodule conflict",
};

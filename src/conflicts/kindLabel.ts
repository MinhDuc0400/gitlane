import type { ConflictFile, ConflictKind, Side } from "../types";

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

/** One line saying what happened on each side, shown above the pick-a-side buttons. */
export const KIND_EXPLANATION: Record<ConflictKind, string> = {
  // Only shown when the file is binary, not UTF-8 or a symlink; a text file opens the editor.
  BothModified: "Both sides changed this file, and it isn't plain text, so pick a side.",
  BothAdded: "Both sides added this file with different content.",
  BothDeleted: "Both sides deleted this file.",
  ModifiedByUsDeletedByThem: "Ours modified it; theirs deleted it.",
  DeletedByUsModifiedByThem: "Ours deleted it; theirs modified it.",
  AddedByUs: "Ours added it; theirs has no such file.",
  AddedByThem: "Theirs added it; ours has no such file.",
  // Only when ours and theirs both exist; a submodule missing a side has that side's stage kind.
  Submodule: "Both sides changed this submodule.",
};

const NO_OURS: ConflictKind[] = ["DeletedByUsModifiedByThem", "AddedByThem", "BothDeleted"];
const NO_THEIRS: ConflictKind[] = ["ModifiedByUsDeletedByThem", "AddedByUs", "BothDeleted"];

export interface SideChoice {
  side: Side;
  label: string;
  /** True when this choice leaves no file: the side it takes has no stage. */
  deletes: boolean;
}

/** The pick-a-side buttons for a file-level conflict. `BothDeleted` has only Ours, labelled Delete. */
export function sideChoices(file: ConflictFile): SideChoice[] {
  const choices: SideChoice[] = [];
  const oursDeletes = NO_OURS.includes(file.kind);
  choices.push({ side: "Ours", label: oursDeletes ? "Delete" : "Keep ours", deletes: oursDeletes });
  if (file.kind !== "BothDeleted") {
    const theirsDeletes = NO_THEIRS.includes(file.kind);
    choices.push({ side: "Theirs", label: theirsDeletes ? "Delete" : "Keep theirs", deletes: theirsDeletes });
  }
  return choices;
}

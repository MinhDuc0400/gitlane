import { expect, test } from "vitest";
import type { ConflictFile, ConflictKind } from "../types";
import { KIND_EXPLANATION, KIND_LABEL, sideChoices } from "./kindLabel";

const f = (kind: ConflictKind, submodule = false): ConflictFile => ({ path: "a", kind, text: false, submodule });
const ours = (d: boolean) => ({ side: "Ours", label: d ? "Delete" : "Keep ours", deletes: d });
const theirs = (d: boolean) => ({ side: "Theirs", label: d ? "Delete" : "Keep theirs", deletes: d });

test("every kind has a label", () => {
  const kinds: ConflictKind[] = ["BothModified", "BothAdded", "BothDeleted", "ModifiedByUsDeletedByThem", "DeletedByUsModifiedByThem", "AddedByUs", "AddedByThem", "Submodule"];
  for (const k of kinds) expect(KIND_LABEL[k].length).toBeGreaterThan(0);
});

test("sideChoices follows which stages exist", () => {
  expect(sideChoices(f("ModifiedByUsDeletedByThem"))).toEqual([ours(false), theirs(true)]);
  expect(sideChoices(f("DeletedByUsModifiedByThem"))).toEqual([ours(true), theirs(false)]);
  expect(sideChoices(f("AddedByThem"))).toEqual([ours(true), theirs(false)]);
  expect(sideChoices(f("AddedByUs"))).toEqual([ours(false), theirs(true)]);
  expect(sideChoices(f("BothDeleted"))).toEqual([ours(true)]);
  expect(sideChoices(f("BothAdded"))).toEqual([ours(false), theirs(false)]);
  expect(sideChoices(f("BothModified"))).toEqual([ours(false), theirs(false)]);
  expect(sideChoices(f("Submodule"))).toEqual([ours(false), theirs(false)]);
});

test("a submodule with a missing side offers Delete, which confirms", () => {
  expect(sideChoices(f("ModifiedByUsDeletedByThem", true))).toEqual([ours(false), theirs(true)]);
  expect(sideChoices(f("DeletedByUsModifiedByThem", true))).toEqual([ours(true), theirs(false)]);
  expect(sideChoices(f("Submodule", true))).toEqual([ours(false), theirs(false)]);
});

test("explanations for a submodule and a non-text both-modified file", () => {
  expect(KIND_EXPLANATION.Submodule).toBe("Both sides changed this submodule.");
  expect(KIND_EXPLANATION.ModifiedByUsDeletedByThem).toBe("Ours modified it; theirs deleted it.");
  expect(KIND_EXPLANATION.BothModified).toBe("Both sides changed this file, and it isn't plain text, so pick a side.");
});

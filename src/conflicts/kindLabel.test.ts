import { expect, test } from "vitest";
import type { ConflictFile, ConflictKind } from "../types";
import { KIND_LABEL, sideChoices } from "./kindLabel";

const f = (kind: ConflictKind): ConflictFile => ({ path: "a", kind, text: false });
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

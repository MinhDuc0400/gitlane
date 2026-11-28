import { expect, test } from "vitest";
import { countBranches, groupBranches } from "./branchTree";

test("groups_by_slash", () => {
  const tree = groupBranches(["feature/a", "feature/b", "main"]);
  expect(tree).toEqual([
    {
      kind: "folder",
      name: "feature",
      path: "feature",
      children: [
        { kind: "branch", name: "a", full: "feature/a" },
        { kind: "branch", name: "b", full: "feature/b" },
      ],
    },
    { kind: "branch", name: "main", full: "main" },
  ]);
});

test("nested_folders", () => {
  expect(groupBranches(["feature/x/y"])).toEqual([
    {
      kind: "folder",
      name: "feature",
      path: "feature",
      children: [
        {
          kind: "folder",
          name: "x",
          path: "feature/x",
          children: [{ kind: "branch", name: "y", full: "feature/x/y" }],
        },
      ],
    },
  ]);
});

test("flat_names_stay_flat", () => {
  expect(groupBranches(["main", "dev"])).toEqual([
    { kind: "branch", name: "main", full: "main" },
    { kind: "branch", name: "dev", full: "dev" },
  ]);
});

test("keeps the input order, a folder sitting where its first branch was", () => {
  const tree = groupBranches(["b", "f/1", "a", "f/2"]);
  expect(tree.map((n) => n.name)).toEqual(["b", "f", "a"]);
});

test("countBranches counts branches at every depth", () => {
  const tree = groupBranches(["f/a", "f/g/b", "main"]);
  expect(countBranches(tree[0])).toBe(2);
  expect(countBranches(tree[1])).toBe(1);
});

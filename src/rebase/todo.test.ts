import { expect, test } from "vitest";
import type { RebasePlan } from "../types";
import { initialRows, groupMessage, moveRow, problem, reconcile, toTodo, type EditorRow } from "./todo";

const commit = (sha: string, message: string) => ({ sha, summary: message.split("\n")[0], message, author: "a", time: 0 });
const plan: RebasePlan = {
  base: "0".repeat(40),
  head: "c".repeat(40),
  branch: "main",
  commits: [commit("a".repeat(40), "A msg"), commit("b".repeat(40), "B msg"), commit("c".repeat(40), "C msg")],
};
const row = (c: string, action: EditorRow["action"], edited: string | null = null): EditorRow => ({
  sha: c.repeat(40),
  summary: `${c} msg`,
  message: `${c.toUpperCase()} msg`,
  action,
  edited,
});

test("initial_rows_newest_first", () => {
  const rows = initialRows(plan);
  expect(rows.map((r) => r.sha[0])).toEqual(["c", "b", "a"]);
  expect(rows.every((r) => r.action === "Pick" && r.edited === null)).toBe(true);
  expect(rows[0].message).toBe("C msg");
});

test("move_row", () => {
  const rows = initialRows(plan);
  expect(moveRow(rows, 0, 2).map((r) => r.sha[0])).toEqual(["b", "a", "c"]);
  expect(moveRow(rows, 2, 0).map((r) => r.sha[0])).toEqual(["a", "c", "b"]);
  expect(moveRow(rows, 1, 1)).toEqual(rows);
  expect(moveRow(rows, 0, 3)).toEqual(rows);
  expect(rows.map((r) => r.sha[0])).toEqual(["c", "b", "a"]);
});

test("to_todo_oldest_first_with_group_messages", () => {
  const rows = [row("d", "Reword", "d2"), row("c", "Fixup"), row("b", "Squash"), row("a", "Pick")];
  expect(toTodo(rows)).toEqual([
    { sha: "a".repeat(40), action: "Pick", message: "A msg\n\nB msg" },
    { sha: "b".repeat(40), action: "Squash", message: null },
    { sha: "c".repeat(40), action: "Fixup", message: null },
    { sha: "d".repeat(40), action: "Reword", message: "d2" },
  ]);
  expect(groupMessage(rows, 3)).toBe("A msg\n\nB msg");
});

test("to_todo_message_rules", () => {
  const rows = [row("c", "Reword"), row("b", "Drop", "x"), row("a", "Pick")];
  expect(toTodo(rows).map((t) => t.message)).toEqual([null, null, "C msg"]);
  // A drop between a squash and its head is ignored; an edited combined message wins.
  const g = [row("c", "Squash"), row("b", "Drop"), row("a", "Pick", "all")];
  expect(toTodo(g).map((t) => t.message)).toEqual(["all", null, null]);
  expect(groupMessage(g, 2)).toBe("A msg\n\nC msg");
});

test("problem_first_squash", () => {
  expect(problem([row("b", "Pick"), row("a", "Squash")])).toContain("oldest kept commit");
  expect(problem([row("b", "Pick"), row("a", "Fixup")])).toContain("oldest kept commit");
  expect(problem([row("c", "Pick"), row("b", "Squash"), row("a", "Drop")])).toContain("oldest kept commit");
  expect(problem([row("b", "Squash"), row("a", "Pick")])).toBeNull();
});

test("problem_empty_message", () => {
  expect(problem([row("a", "Reword", "  \n")])).toBe("A commit message can't be empty.");
  expect(problem([row("b", "Squash"), row("a", "Pick", "")])).toBe("A commit message can't be empty.");
  expect(problem([row("a", "Reword", "ok")])).toBeNull();
});

test("problem_leaves_comment_only_messages_to_the_core", () => {
  // git's commit.cleanup and core.commentChar decide; the core checks with the real config.
  expect(problem([row("a", "Reword", "# just a note\n")])).toBeNull();
  expect(problem([row("a", "Reword", "# a\n\n# b\n")])).toBeNull();
  expect(problem([row("b", "Squash"), row("a", "Pick", "#1\n#2")])).toBeNull();
  // An empty or whitespace-only message is still refused.
  expect(problem([row("a", "Reword", "")])).toBe("A commit message can't be empty.");
  expect(problem([row("a", "Reword", "   \n")])).toBe("A commit message can't be empty.");
});

test("reconcile_resets_a_combined_message_when_the_group_changes", () => {
  const rows = [row("c", "Pick"), row("b", "Squash"), row("a", "Pick", "typed")];
  // Typing in the box keeps the text.
  expect(reconcile(rows, rows)[2].edited).toBe("typed");
  // A row joins the group (its action changes to Squash or Fixup): fresh combined message.
  for (const a of ["Squash", "Fixup"] as const) {
    const next = [row("c", a), row("b", "Squash"), row("a", "Pick", "typed")];
    expect(reconcile(rows, next)[2].edited).toBeNull();
  }
  // A member leaves (dropped) or the order changes.
  expect(reconcile(rows, [row("c", "Pick"), row("b", "Drop"), row("a", "Pick", "typed")])[2].edited).toBeNull();
  const g = [row("c", "Squash"), row("b", "Squash"), row("a", "Pick", "typed")];
  expect(reconcile(g, [row("b", "Squash"), row("c", "Squash"), row("a", "Pick", "typed")])[2].edited).toBeNull();
  // A Pick head without a squash any more carries no message.
  expect(reconcile(rows, [row("c", "Pick"), row("b", "Pick"), row("a", "Pick", "typed")])[2].edited).toBeNull();
});

test("reconcile_keeps_a_reword_message_until_a_squash_joins", () => {
  const rows = [row("b", "Pick"), row("a", "Reword", "reworded")];
  // An unrelated change keeps the reword text; a fixup joining does not change the message box.
  expect(reconcile(rows, [row("b", "Drop"), row("a", "Reword", "reworded")])[1].edited).toBe("reworded");
  expect(reconcile(rows, [row("b", "Fixup"), row("a", "Reword", "reworded")])[1].edited).toBe("reworded");
  // A squash joining: the combined box starts from the group's messages, not the reword text.
  const next = reconcile(rows, [row("b", "Squash"), row("a", "Reword", "reworded")]);
  expect(next[1].edited).toBeNull();
  expect(toTodo(next)[0].message).toBe("A msg\n\nB msg");
});

test("group_message_lists_squashed_messages_oldest_first", () => {
  const rows = [row("c", "Squash"), row("b", "Squash"), row("a", "Pick")];
  expect(groupMessage(rows, 2)).toBe("A msg\n\nB msg\n\nC msg");
  expect(groupMessage([row("c", "Squash"), row("b", "Fixup"), row("a", "Pick")], 2)).toBe("A msg\n\nC msg");
});

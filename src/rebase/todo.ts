import type { PlanCommit, RebaseAction, RebasePlan, TodoItem } from "../types";

/** Same texts as the core's `FIRST_SQUASH` and `EMPTY_MSG` in `rebase.rs`. */
const FIRST_SQUASH = "The oldest kept commit can't be squashed or fixed up: there is no commit before it to combine with.";
export const EMPTY_MSG = "A commit message can't be empty.";

/** Every non-blank line is a `#` comment, which git drops: the message would end up empty. */
export const onlyComments = (message: string) =>
  message.split("\n").every((l) => l.trim() === "" || l.startsWith("#"));

/** One editor row. Rows are listed newest first, like the graph. */
export interface EditorRow {
  sha: string;
  summary: string;
  message: string;
  action: RebaseAction;
  /** The user's text for the group head's message; null = untouched. */
  edited: string | null;
}

const isHead = (a: RebaseAction) => a === "Pick" || a === "Reword";

export function initialRows(plan: RebasePlan): EditorRow[] {
  return [...plan.commits]
    .reverse()
    .map((c: PlanCommit) => ({ sha: c.sha, summary: c.summary, message: c.message, action: "Pick", edited: null }));
}

export function moveRow(rows: EditorRow[], from: number, to: number): EditorRow[] {
  if (from === to || from < 0 || to < 0 || from >= rows.length || to >= rows.length) return rows;
  const out = [...rows];
  const [r] = out.splice(from, 1);
  out.splice(to, 0, r);
  return out;
}

/** The Squash/Fixup rows above (newer than) the group head at `head`, drops skipped. */
function members(rows: EditorRow[], head: number): EditorRow[] {
  const out: EditorRow[] = [];
  for (let j = head - 1; j >= 0 && !isHead(rows[j].action); j--) {
    if (rows[j].action !== "Drop") out.push(rows[j]);
  }
  return out;
}

/** The default combined message: the head's, then each squashed message oldest first; fixups add nothing. */
export function groupMessage(rows: EditorRow[], head: number): string {
  // `members` walks up from the head: oldest first already.
  const squashed = members(rows, head)
    .filter((r) => r.action === "Squash")
    .map((r) => r.message);
  return [rows[head].message, ...squashed].join("\n\n");
}

export const hasSquash = (rows: EditorRow[], head: number) => members(rows, head).some((r) => r.action === "Squash");

function headMessage(rows: EditorRow[], i: number): string | null {
  const r = rows[i];
  return r.edited ?? (hasSquash(rows, i) ? groupMessage(rows, i) : r.action === "Reword" ? r.message : null);
}

export function problem(rows: EditorRow[]): string | null {
  let seenHead = false;
  for (let i = rows.length - 1; i >= 0; i--) {
    const a = rows[i].action;
    if (isHead(a)) seenHead = true;
    else if (a !== "Drop" && !seenHead) return FIRST_SQUASH;
  }
  for (let i = 0; i < rows.length; i++) {
    if (!isHead(rows[i].action)) continue;
    const m = headMessage(rows, i);
    if (m !== null && (m.trim() === "" || onlyComments(m))) return EMPTY_MSG;
  }
  return null;
}

/** What the group at head `i` combines: its Squash / Fixup members in order; null when `i` is no group head. */
function groupKey(rows: EditorRow[], i: number): string | null {
  return isHead(rows[i].action) ? members(rows, i).map((r) => `${r.sha}:${r.action}`).join(",") : null;
}

/**
 * `next` after a change to `prev`, with typed messages kept only where they still apply: a Pick
 * without a squash carries none, and a head whose group changed (a row moved in or out, or its
 * action changed to or from Squash / Fixup / Drop) starts again from the fresh combined message,
 * so neither a stale combined text nor a Reword's own text carries into the Combined box.
 */
export function reconcile(prev: EditorRow[], next: EditorRow[]): EditorRow[] {
  return next.map((r, i) => {
    if (r.edited === null) return r;
    if (!isHead(r.action)) return { ...r, edited: null };
    const squashNow = hasSquash(next, i);
    if (r.action === "Pick" && !squashNow) return { ...r, edited: null };
    const p = prev.findIndex((x) => x.sha === r.sha);
    const squashBefore = p >= 0 && isHead(prev[p].action) && hasSquash(prev, p);
    const changed = (p >= 0 ? groupKey(prev, p) : null) !== groupKey(next, i);
    return changed && (squashNow || squashBefore) ? { ...r, edited: null } : r;
  });
}

/** The core's todo: oldest first; only a group head carries a message. */
export function toTodo(rows: EditorRow[]): TodoItem[] {
  return rows
    .map((r, i) => ({ sha: r.sha, action: r.action, message: isHead(r.action) ? headMessage(rows, i) : null }))
    .reverse();
}

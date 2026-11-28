import { useCallback, useEffect, useRef, useState } from "react";
import { trapTab } from "../dialogs/focusTrap";
import type { RebaseAction, RebasePlan, TodoItem } from "../types";
import { groupMessage, hasSquash, initialRows, moveRow, problem, reconcile, toTodo, type EditorRow } from "./todo";
import "./rebase.css";

export type OpenRebaseEditor = (plan: RebasePlan) => Promise<TodoItem[] | null>;

const ACTIONS: [RebaseAction, string][] = [
  ["Pick", "Pick"],
  ["Reword", "Reword"],
  ["Squash", "Squash into below"],
  ["Fixup", "Fixup into below"],
  ["Drop", "Drop"],
];

function RebaseEditor({ plan, onDone }: { plan: RebasePlan; onDone: (todo: TodoItem[] | null) => void }) {
  const [rows, setRows] = useState(() => initialRows(plan));
  const [dragging, setDragging] = useState<number | null>(null);
  const [over, setOver] = useState<number | null>(null);
  const refocus = useRef<string | null>(null);
  const els = useRef(new Map<string, HTMLLIElement>());
  const dialog = useRef<HTMLDivElement>(null);
  useEffect(() => {
    // Take focus on open so Esc and Alt+arrows work without a click first.
    dialog.current?.querySelector<HTMLElement>(".rebase-row")?.focus();
  }, []);
  useEffect(() => {
    if (refocus.current) els.current.get(refocus.current)?.focus();
    refocus.current = null;
  }, [rows]);

  /** A typed message only means something on a group head that needs one, for the group it was typed for. */
  const update = (next: EditorRow[]) => setRows(reconcile(rows, next));
  const setAction = (i: number, action: RebaseAction) =>
    update(rows.map((r, j) => (j === i ? { ...r, action, edited: null } : r)));
  const setEdited = (i: number, edited: string) => update(rows.map((r, j) => (j === i ? { ...r, edited } : r)));
  const move = (from: number, to: number) => {
    refocus.current = rows[from]?.sha ?? null;
    update(moveRow(rows, from, to));
  };

  const issue = problem(rows);
  const msgBox = (r: EditorRow, i: number, label: string, value: string) => (
    <div className="rebase-msg">
      <label htmlFor={`rebase-msg-${r.sha}`}>{label}</label>
      <textarea id={`rebase-msg-${r.sha}`} rows={4} value={value} onChange={(e) => setEdited(i, e.target.value)} />
    </div>
  );

  return (
    <div className="modal-backdrop" onMouseDown={(e) => e.target === e.currentTarget && onDone(null)}>
      <div
        ref={dialog}
        className="modal rebase-modal"
        role="dialog"
        aria-modal="true"
        aria-label={`Interactive rebase of ${plan.branch}`}
        onKeyDown={(e) => {
          trapTab(e, dialog.current);
          if (e.key === "Escape" && !e.nativeEvent.isComposing && e.keyCode !== 229) {
            e.preventDefault();
            onDone(null);
          }
        }}
      >
        <h2>Interactive rebase of {plan.branch}</h2>
        <p className="rebase-note">Newest at top. Squash and fixup combine a commit into the one below it.</p>
        <ul className="rebase-list">
          {rows.map((r, i) => (
            <li
              key={r.sha}
              ref={(el) => {
                if (el) els.current.set(r.sha, el);
                else els.current.delete(r.sha);
              }}
              tabIndex={0}
              className={`rebase-row${r.action === "Drop" ? " dropped" : ""}${dragging === i ? " dragging" : ""}${over === i && dragging !== i ? " drop-target" : ""}`}
              onKeyDown={(e) => {
                if (e.target !== e.currentTarget || !e.altKey) return;
                if (e.key === "ArrowUp") {
                  e.preventDefault();
                  move(i, i - 1);
                } else if (e.key === "ArrowDown") {
                  e.preventDefault();
                  move(i, i + 1);
                }
              }}
              onDragOver={(e) => {
                if (dragging === null) return;
                e.preventDefault();
                setOver(i);
              }}
              onDrop={(e) => {
                e.preventDefault();
                if (dragging !== null) move(dragging, i);
                setDragging(null);
                setOver(null);
              }}
            >
              <div
                className="rebase-line"
                draggable
                onDragStart={(e) => {
                  if (e.dataTransfer) e.dataTransfer.effectAllowed = "move";
                  setDragging(i);
                }}
                onDragEnd={() => {
                  setDragging(null);
                  setOver(null);
                }}
              >
                <span className="rebase-handle" aria-label="Drag to reorder">
                  ⠿
                </span>
                <select aria-label={`Action for ${r.sha.slice(0, 7)}`} value={r.action} onChange={(e) => setAction(i, e.target.value as RebaseAction)}>
                  {ACTIONS.map(([v, label]) => (
                    <option key={v} value={v}>
                      {label}
                    </option>
                  ))}
                </select>
                <span className="rebase-sha">{r.sha.slice(0, 7)}</span>
                <span className="rebase-summary">{r.summary}</span>
              </div>
              {r.action === "Reword" && !hasSquash(rows, i) && msgBox(r, i, "Message", r.edited ?? r.message)}
              {(r.action === "Pick" || r.action === "Reword") && hasSquash(rows, i) &&
                msgBox(r, i, "Combined message", r.edited ?? groupMessage(rows, i))}
            </li>
          ))}
        </ul>
        <div className="modal-buttons rebase-footer">
          <span className="rebase-problem">{issue}</span>
          <button type="button" onClick={() => onDone(null)}>
            Cancel
          </button>
          <button type="button" className="primary" disabled={issue !== null} onClick={() => onDone(toTodo(rows))}>
            Start rebase
          </button>
        </div>
      </div>
    </div>
  );
}

let nextId = 0;

/** `openEditor(plan)` opens the modal rendered by `host`; it resolves with the todo or `null`. */
export function useRebaseEditor(): { openEditor: OpenRebaseEditor; host: JSX.Element | null } {
  const [open, setOpen] = useState<{ id: number; plan: RebasePlan; resolve: (t: TodoItem[] | null) => void } | null>(null);
  const current = useRef(open);
  current.current = open;

  const openEditor = useCallback<OpenRebaseEditor>(
    (plan) =>
      new Promise((resolve) => {
        // A second open replaces the first, which counts as cancelled.
        current.current?.resolve(null);
        setOpen({ id: ++nextId, plan, resolve });
      }),
    [],
  );

  const host = open ? (
    <RebaseEditor
      key={open.id}
      plan={open.plan}
      onDone={(t) => {
        open.resolve(t);
        setOpen(null);
      }}
    />
  ) : null;
  return { openEditor, host };
}

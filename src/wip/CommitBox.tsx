import { useRef, useState } from "react";
import { commitDetails } from "../api";
import { keyOf, matches } from "../keys/actions";

interface Props {
  root: string;
  /** HEAD sha; null on an unborn branch (nothing to amend). */
  head: string | null;
  stagedCount: number;
  busy: boolean;
  /** Resolves true when the commit succeeded (the box then clears itself). */
  onCommit: (message: string, amend: boolean) => Promise<boolean>;
}

interface Draft {
  summary: string;
  description: string;
  amend: boolean;
}

// Drafts live for the app's lifetime, per repo, so switching tabs does not lose a message.
const drafts = new Map<string, Draft>();
const EMPTY: Draft = { summary: "", description: "", amend: false };

function split(text: string): { summary: string; body: string } {
  const t = text.replace(/\s+$/, "");
  const nl = t.indexOf("\n");
  return nl < 0 ? { summary: t, body: "" } : { summary: t.slice(0, nl), body: t.slice(nl + 1).replace(/^\s*\n/, "") };
}

/** Summary, description and the commit button. The caller re-mounts it (`key`) per repo. */
export function CommitBox({ root, head, stagedCount, busy, onCommit }: Props) {
  const [draft, setDraft] = useState<Draft>(() => drafts.get(root) ?? EMPTY);
  // The newest draft, outside React's updaters: a commit finishing after this box unmounted
  // must still reach the Map, or the committed message would come back.
  const current = useRef(draft);
  const write = (next: Draft) => {
    current.current = next;
    drafts.set(root, next);
    setDraft(next);
  };
  const update = (patch: Partial<Draft>) => write({ ...current.current, ...patch });

  const { summary, description, amend } = draft;
  const canCommit = summary.trim() !== "" && !busy && (stagedCount > 0 || amend);

  const submit = async () => {
    if (!canCommit) return;
    const message = description.trim() === "" ? summary : `${summary}\n\n${description}`;
    if (await onCommit(message, amend)) update(EMPTY);
  };

  const toggleAmend = (on: boolean) => {
    update({ amend: on });
    if (!on || summary.trim() !== "" || head === null) return;
    commitDetails(root, head).then(
      (d) => {
        const { summary: s, body } = split(d.message);
        // Only fill an untouched box: the user may have typed while this loaded.
        const cur = current.current;
        if (cur.summary.trim() === "" && cur.amend) write({ ...cur, summary: s, description: body });
      },
      () => {}, // the message is a convenience; amending still works without it
    );
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    // ⌘⏎ (the registry's `commit`) runs the button's own submit, so it obeys the same rules.
    if (matches(e.nativeEvent, keyOf("commit"))) {
      e.preventDefault();
      void submit();
    }
  };

  return (
    <div className="commit-box" onKeyDown={onKeyDown}>
      <input
        placeholder="Summary"
        aria-label="Summary"
        value={summary}
        onChange={(e) => update({ summary: e.target.value })}
      />
      <textarea
        placeholder="Description"
        aria-label="Description"
        rows={3}
        value={description}
        onChange={(e) => update({ description: e.target.value })}
      />
      <label className="commit-amend">
        <input type="checkbox" checked={amend} onChange={(e) => toggleAmend(e.target.checked)} />
        Amend previous commit
      </label>
      <button className="commit-button" disabled={!canCommit} onClick={() => void submit()}>
        {amend ? "Amend previous commit" : `Commit changes to ${stagedCount} ${stagedCount === 1 ? "file" : "files"}`}
      </button>
    </div>
  );
}

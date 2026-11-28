import { useEffect, useMemo, useRef, useState } from "react";
import { conflictDoc } from "../api";
import type { RunOp } from "../ops/useOps";
import type { ConflictDoc, ConflictFile } from "../types";
import { applyChoice, blockAt, hasLeftoverMarkers, parseBlocks, type Choice } from "./chunks";
import { createPane, type Pane } from "./cmPane";
import { confirmAction } from "../dialogs/confirm";
import type { Side } from "../types";
import { KIND_EXPLANATION, KIND_LABEL, sideChoices } from "./kindLabel";
import "./conflicts.css";

export interface ConflictViewProps {
  root: string;
  file: ConflictFile;
  run: RunOp;
  onClose: () => void;
}

const STRAY_MARKERS = "Conflict markers remain that aren't a complete conflict. Fix them by hand, then Mark resolved.";

const separatorOf = (text: string): "\n" | "\r\n" => (text.includes("\r\n") ? "\r\n" : "\n");
const message = (e: unknown) => (typeof e === "string" ? e : e instanceof Error ? e.message : String(e));

/** A text conflict opens the three-pane editor; every other conflict is a pick-a-side choice. */
export function ConflictView(props: ConflictViewProps) {
  const { file } = props;
  return file.text && file.kind === "BothModified" ? <TextConflictEditor {...props} /> : <SideChooser {...props} />;
}

/** File-level conflicts (modified-vs-deleted, added-by-one, both added, binary, submodule): keep a side or delete. */
function SideChooser({ file, run, onClose }: ConflictViewProps) {
  const [busy, setBusy] = useState(false);

  // Busy from the first click, so a second click cannot open another confirmation.
  const choose = async (side: Side, deletes: boolean) => {
    setBusy(true);
    try {
      if (deletes && !(await confirmAction(`Delete ${file.path}? The file is removed from the working copy and the index.`, "Delete"))) return;
      const out = await run({ kind: "TakeSide", path: file.path, side }, { stream: false });
      if (out.ok) onClose();
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="conflict-view" aria-label="Conflict">
      <div className="diff-toolbar">
        <span className="diff-path" title={file.path}>
          {file.path}
        </span>
        <span className="conflict-kind">{KIND_LABEL[file.kind]}</span>
        <button className="diff-close" aria-label="Close conflict" onClick={onClose}>
          ×
        </button>
      </div>
      <div className="conflict-sides">
        <p>{KIND_EXPLANATION[file.kind]}</p>
        <div className="conflict-side-actions">
          {sideChoices(file).map((c) => (
            <button key={c.side} className="diff-act" disabled={busy} onClick={() => void choose(c.side, c.deletes)}>
              {c.label}
            </button>
          ))}
        </div>
      </div>
    </section>
  );
}

/** The three-pane editor for a text conflict: Ours and Theirs to read, Output to edit and save. */
function TextConflictEditor({ root, file, run, onClose }: ConflictViewProps) {
  const [doc, setDoc] = useState<ConflictDoc | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [output, setOutput] = useState("");
  const [cursor, setCursor] = useState(0);
  const [saving, setSaving] = useState(false);
  const oursEl = useRef<HTMLDivElement>(null);
  const theirsEl = useRef<HTMLDivElement>(null);
  const outputEl = useRef<HTMLDivElement>(null);
  const outPane = useRef<Pane | null>(null);

  useEffect(() => {
    let live = true;
    setDoc(null);
    setError(null);
    conflictDoc(root, file.path).then(
      (d) => live && setDoc(d),
      (e) => live && setError(message(e)),
    );
    return () => {
      live = false;
    };
  }, [root, file.path]);

  useEffect(() => {
    if (!doc || !oursEl.current || !theirsEl.current || !outputEl.current) return;
    const side = (el: HTMLElement, text: string) => createPane(el, { text, readOnly: true, lineSeparator: separatorOf(text) });
    const ours = side(oursEl.current, doc.ours);
    const theirs = side(theirsEl.current, doc.theirs);
    const out = createPane(outputEl.current, { text: doc.output, readOnly: false, lineSeparator: separatorOf(doc.output) });
    out.onChange((text) => {
      setOutput(text);
      setCursor(out.cursor());
    });
    outPane.current = out;
    setOutput(out.getText());
    setCursor(out.cursor());
    return () => {
      outPane.current = null;
      ours.destroy();
      theirs.destroy();
      out.destroy();
    };
  }, [doc]);

  const blocks = useMemo(() => parseBlocks(output), [output]);
  const leftover = useMemo(() => hasLeftoverMarkers(output), [output]);
  const current = blockAt(blocks, cursor);
  // `applyChoice` does not check `malformed`: a block without its `=======` or `>>>>>>>` is fixed by hand.
  const actionable = current >= 0 && !blocks[current].malformed;
  const stray = leftover && blocks.every((b) => b.malformed);
  const anchor = current >= 0 ? blocks[current].from : cursor;
  const prev = blocks.filter((b) => b.from < anchor).pop();
  const next = blocks.find((b) => b.from > cursor);

  const take = (choice: Choice) => {
    const pane = outPane.current;
    if (!pane || !actionable) return;
    const block = blocks[current];
    pane.setText(applyChoice(pane.getText(), block, choice));
    pane.setCursor(block.from);
  };

  const markResolved = async () => {
    const pane = outPane.current;
    if (!pane) return;
    setSaving(true);
    const out = await run({ kind: "ResolveFile", path: file.path, content: pane.getText() }, { stream: false });
    if (out.ok) onClose();
    else setSaving(false);
  };

  return (
    <section className="conflict-view" aria-label="Conflict">
      <div className="diff-toolbar">
        <span className="diff-path" title={file.path}>
          {file.path}
        </span>
        <span className="conflict-kind">{KIND_LABEL[file.kind]}</span>
        <button className="diff-close" aria-label="Close conflict" onClick={onClose}>
          ×
        </button>
      </div>
      {error !== null ? (
        <div className="diff-notice error" role="alert">
          {error}
        </div>
      ) : !doc ? (
        <div className="diff-notice">Loading…</div>
      ) : (
        <>
          <div className="conflict-toolbar">
            <button className="diff-act" disabled={!prev} onClick={() => prev && outPane.current?.setCursor(prev.from)}>
              Previous conflict
            </button>
            <button className="diff-act" disabled={!next} onClick={() => next && outPane.current?.setCursor(next.from)}>
              Next conflict
            </button>
            <span className="conflict-gap" />
            <button className="diff-act" disabled={!actionable} onClick={() => take("ours")}>
              Take ours
            </button>
            <button className="diff-act" disabled={!actionable} onClick={() => take("theirs")}>
              Take theirs
            </button>
            <button className="diff-act" disabled={!actionable} onClick={() => take("both")}>
              Take both
            </button>
            <span className="conflict-stray">{stray ? STRAY_MARKERS : ""}</span>
            <button className="diff-act primary" disabled={leftover || saving} onClick={() => void markResolved()}>
              Mark resolved
            </button>
          </div>
          <div className="conflict-panes">
            <section className="conflict-pane" aria-label="Ours">
              <h3>Ours</h3>
              <div ref={oursEl} className="conflict-editor" />
            </section>
            <section className="conflict-pane" aria-label="Theirs">
              <h3>Theirs</h3>
              <div ref={theirsEl} className="conflict-editor" />
            </section>
            <section className="conflict-pane" aria-label="Output">
              <h3>Output</h3>
              <div ref={outputEl} className="conflict-editor" />
            </section>
          </div>
        </>
      )}
    </section>
  );
}

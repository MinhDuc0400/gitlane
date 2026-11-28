// The only module that imports CodeMirror, so tests can swap it for an in-memory pane.
import { EditorSelection, EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";

export interface Pane {
  /** The text with the pane's own line separator (`state.sliceDoc()`), so CRLF is kept. */
  getText(): string;
  setText(text: string): void;
  /** Offsets count characters of `getText()`, so a CRLF line break is two. */
  cursor(): number;
  setCursor(offset: number): void;
  /** Called after the text or the cursor changes. */
  onChange(fn: (text: string) => void): void;
  destroy(): void;
}

const theme = EditorView.theme(
  {
    "&": { height: "100%", backgroundColor: "#0f1114", color: "#d7dae0", fontSize: "12px" },
    ".cm-scroller": { fontFamily: "ui-monospace, Menlo, monospace", lineHeight: "18px" },
    ".cm-content": { caretColor: "#fff" },
    "&.cm-focused .cm-cursor": { borderLeftColor: "#fff" },
    "&.cm-focused": { outline: "none" },
    ".cm-selectionBackground, &.cm-focused .cm-selectionBackground, ::selection": { backgroundColor: "#29406b" },
  },
  { dark: true },
);

export function createPane(
  parent: HTMLElement,
  opts: { text: string; readOnly: boolean; lineSeparator: "\n" | "\r\n" },
): Pane {
  const listeners: ((text: string) => void)[] = [];
  let text = opts.text;
  const view = new EditorView({
    parent,
    state: EditorState.create({
      doc: opts.text,
      extensions: [
        theme,
        EditorState.lineSeparator.of(opts.lineSeparator),
        EditorState.readOnly.of(opts.readOnly),
        EditorView.editable.of(!opts.readOnly),
        EditorView.updateListener.of((u) => {
          if (!u.docChanged && !u.selectionSet) return;
          // Slice only when the text changed: a cursor move reuses the last copy.
          if (u.docChanged) text = u.state.sliceDoc();
          listeners.forEach((f) => f(text));
        }),
      ],
    }),
  });
  // CodeMirror counts a line break as one position whatever the separator; text offsets count
  // its characters. `extra` is the difference per line break.
  const sep = opts.lineSeparator;
  const extra = sep.length - 1;
  const toOffset = (pos: number) => pos + (view.state.doc.lineAt(pos).number - 1) * extra;
  const toPos = (offset: number) => {
    if (extra === 0) return offset;
    let breaks = 0;
    for (let i = text.indexOf(sep); i !== -1 && i + sep.length <= offset; i = text.indexOf(sep, i + sep.length)) breaks++;
    return offset - breaks * extra;
  };
  return {
    getText: () => view.state.sliceDoc(),
    setText: (next) => view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: next } }),
    cursor: () => toOffset(view.state.selection.main.head),
    setCursor: (offset) => {
      const at = Math.max(0, Math.min(toPos(offset), view.state.doc.length));
      view.dispatch({ selection: EditorSelection.cursor(at), scrollIntoView: true });
      view.focus();
    },
    onChange: (fn) => {
      listeners.push(fn);
    },
    destroy: () => view.destroy(),
  };
}

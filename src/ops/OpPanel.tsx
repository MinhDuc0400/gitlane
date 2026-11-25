import { useEffect, useRef } from "react";
import type { OpPanelState } from "./useOps";

interface Props {
  state: OpPanelState;
  onCancel: () => void;
  onClose: () => void;
}

/** Output of a streamed op (hooks, fetch, push), docked at the bottom of the centre area. */
export function OpPanel({ state, onCancel, onClose }: Props) {
  const scroll = useRef<HTMLDivElement>(null);
  // Follow the output as it arrives.
  useEffect(() => {
    const el = scroll.current;
    if (el) el.scrollTop = el.scrollHeight;
  }, [state.lines]);

  return (
    <section className="op-panel" aria-label="Operation output">
      <header className="op-panel-head">
        <span className="op-panel-label">{state.label}</span>
        {state.running && <span className="op-panel-status">Running…</span>}
        {state.running ? (
          <button onClick={onCancel}>Cancel</button>
        ) : (
          state.error !== null && <button onClick={onClose}>Close</button>
        )}
      </header>
      <div className="op-panel-lines" ref={scroll}>
        {state.lines.map((l, i) => (
          <div key={i} className={l.stderr ? "op-line stderr" : "op-line"}>
            {l.text}
          </div>
        ))}
      </div>
      {state.error !== null && (
        <div className="op-panel-error" role="alert">
          {state.error}
        </div>
      )}
    </section>
  );
}

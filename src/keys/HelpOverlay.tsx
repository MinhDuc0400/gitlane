import { useEffect, useRef } from "react";
import { trapTab } from "../dialogs/focusTrap";
import { ACTIONS, formatKey } from "./actions";

/**
 * The shortcut list, read from the registry. Opening it moves focus into it; Esc (handled here,
 * and as the `closeView` action when focus is elsewhere) and the `help` key (⌘/ on a Mac) close it.
 */
export function HelpOverlay({ open, onClose }: { open: boolean; onClose: () => void }) {
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (open) box.current?.focus();
  }, [open]);
  if (!open) return null;
  return (
    <div className="modal-backdrop" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div
        ref={box}
        className="modal help-overlay"
        role="dialog"
        aria-modal="true"
        aria-label="Keyboard shortcuts"
        tabIndex={-1}
        onKeyDown={(e) => {
          trapTab(e, box.current);
          if (e.key === "Escape") {
            e.preventDefault();
            onClose();
          }
        }}
      >
        <h2>Keyboard shortcuts</h2>
        <table>
          <tbody>
            {ACTIONS.map((a) => (
              <tr key={a.id}>
                <td>{a.label}</td>
                <td>
                  <kbd>{formatKey(a.key)}</kbd>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
        <div className="modal-buttons">
          <button aria-label="Close shortcuts" onClick={onClose}>
            Close
          </button>
        </div>
      </div>
    </div>
  );
}

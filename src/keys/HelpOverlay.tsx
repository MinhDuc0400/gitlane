import { ACTIONS, formatKey } from "./actions";

/** The shortcut list, read from the registry. Esc (the `closeView` action) and ⌘/ close it. */
export function HelpOverlay({ open, onClose }: { open: boolean; onClose: () => void }) {
  if (!open) return null;
  return (
    <div className="modal-backdrop" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div
        className="modal help-overlay"
        role="dialog"
        aria-modal="true"
        aria-label="Keyboard shortcuts"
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

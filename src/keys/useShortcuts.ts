import { useEffect, useRef } from "react";
import { ACTIONS, isTyping, matches } from "./actions";
import { installBrowserKeyGuard, preventedByGuard } from "./browserKeys";
import { modPressed } from "./platform";

/** Actions that still fire while a modal dialog is open: they close it or show the list. */
const OVER_MODAL = new Set(["closeView", "help"]);

/**
 * Runs `handlers[action.id]` when its key is pressed anywhere in the window. An action without a
 * handler (disabled, or owned by another component) is left alone. In a text field only actions
 * marked `whileTyping` fire; a key a component already handled (`preventDefault`) is skipped.
 * While a modal dialog is open only `closeView` and `help` fire; another bound mod key (⌘ on a Mac,
 * Ctrl elsewhere) is still prevented, so it does not reach the window menu (⌘W would close the window).
 * On Windows and Linux the browser engine's own accelerators (F5, Ctrl+R / P / F / G, F3) are prevented
 * for every key press, bound or not; a bound one still runs here.
 */
export function useShortcuts(handlers: Partial<Record<string, () => void>>, enabled: boolean): void {
  const latest = useRef(handlers);
  latest.current = handlers;
  useEffect(() => installBrowserKeyGuard(), []);
  useEffect(() => {
    if (!enabled) return;
    const onKey = (e: KeyboardEvent) => {
      if ((e.defaultPrevented && !preventedByGuard(e)) || e.isComposing) return;
      const typing = isTyping(e.target);
      for (const a of ACTIONS) {
        const run = latest.current[a.id];
        if (!run || !matches(e, a.key)) continue;
        if (typing && !a.whileTyping) return;
        if (!OVER_MODAL.has(a.id) && document.querySelector('[aria-modal="true"]') !== null) {
          if (modPressed(e)) e.preventDefault();
          return;
        }
        e.preventDefault();
        run();
        return;
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [enabled]);
}

import { useEffect, useRef } from "react";
import { ACTIONS, isTyping, matches } from "./actions";

/**
 * Runs `handlers[action.id]` when its key is pressed anywhere in the window. An action without a
 * handler (disabled, or owned by another component) is left alone. In a text field only actions
 * marked `whileTyping` fire; a key a component already handled (`preventDefault`) is skipped.
 */
export function useShortcuts(handlers: Partial<Record<string, () => void>>, enabled: boolean): void {
  const latest = useRef(handlers);
  latest.current = handlers;
  useEffect(() => {
    if (!enabled) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.defaultPrevented || e.isComposing) return;
      const typing = isTyping(e.target);
      for (const a of ACTIONS) {
        const run = latest.current[a.id];
        if (!run || !matches(e, a.key)) continue;
        if (typing && !a.whileTyping) return;
        e.preventDefault();
        run();
        return;
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [enabled]);
}

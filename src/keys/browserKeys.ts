import { platform } from "./platform";

/**
 * Keys the browser engine would act on by itself, and the app has no use for as browser
 * features. WebView2 (Windows) leaves its accelerators on: F5 / Ctrl+R reload the page and lose
 * the app's state, Ctrl+P prints, F3 / Ctrl+G / Ctrl+F open its find bar. WKWebView has none of
 * these, so this is for platform "other" only.
 */
export function isBrowserAccelerator(e: KeyboardEvent): boolean {
  if (e.altKey || e.metaKey) return false;
  const key = e.key.toLowerCase();
  if (key === "f5" || key === "f3") return true;
  if (!e.ctrlKey) return false;
  if (key === "r") return true; // reload, hard reload (with Shift)
  return !e.shiftKey && (key === "p" || key === "g" || key === "f");
}

// Events the guard prevented itself, so `useShortcuts` can tell them from a key a component
// handled (`preventDefault` is how a component says "mine").
const guarded = new WeakSet<Event>();

/** Whether `e` was prevented only by [`installBrowserKeyGuard`]'s listener. */
export function preventedByGuard(e: Event): boolean {
  return guarded.has(e);
}

const onKey = (e: KeyboardEvent) => {
  if (platform() !== "other" || e.defaultPrevented || !isBrowserAccelerator(e)) return;
  guarded.add(e);
  e.preventDefault();
};
let installs = 0;

/**
 * A capture-phase window listener that prevents the browser's own action for
 * [`isBrowserAccelerator`] keys, whether or not an app action is bound to them and also while
 * typing. It never stops propagation, so a bound action (Ctrl+F find, Ctrl+R reload) still runs.
 * Does nothing on a Mac. Several components may install it (one listener serves them all); the
 * returned function removes this caller's share.
 */
export function installBrowserKeyGuard(): () => void {
  if (installs++ === 0) window.addEventListener("keydown", onKey, true);
  let removed = false;
  return () => {
    if (removed) return;
    removed = true;
    if (--installs === 0) window.removeEventListener("keydown", onKey, true);
  };
}

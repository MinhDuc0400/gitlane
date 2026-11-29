import { modPressed, platform } from "./platform";

/** One keyboard shortcut. `key` is `mod+shift+f`-style: modifiers, then the key, all lower case. */
export interface ShortcutAction {
  id: string;
  label: string;
  key: string;
  /** Fires while focus is in a text field. Only mod-combinations (⌘ or Ctrl) may set it; ops never do. */
  whileTyping?: boolean;
}

// The default set (Phase 5 builder call 1). Our choice, conventional on each platform (`mod` is ⌘ on a Mac, Ctrl elsewhere): change a line to rebind.
export const ACTIONS: ShortcutAction[] = [
  { id: "find", label: "Find commits", key: "mod+f", whileTyping: true },
  { id: "reload", label: "Reload the tab", key: "mod+r", whileTyping: true },
  { id: "fetch", label: "Fetch", key: "mod+shift+f" },
  { id: "pull", label: "Pull (repo default)", key: "mod+shift+l" },
  { id: "push", label: "Push", key: "mod+shift+p" },
  { id: "newBranch", label: "New branch", key: "mod+b" },
  { id: "stash", label: "Stash changes", key: "mod+shift+s" },
  { id: "closeTab", label: "Close tab", key: "mod+w", whileTyping: true },
  { id: "toggleSidebar", label: "Show or hide the side panel", key: "mod+\\", whileTyping: true },
  { id: "help", label: "Show keyboard shortcuts", key: "mod+/", whileTyping: true },
  { id: "closeView", label: "Close the diff or conflict view", key: "escape" },
  // Handled by the commit box itself, where focus is in its fields.
  { id: "commit", label: "Commit (in the commit box)", key: "mod+enter", whileTyping: true },
];

/** The key bound to `id`. */
export function keyOf(id: string): string {
  const a = ACTIONS.find((x) => x.id === id);
  if (!a) throw new Error(`no shortcut ${id}`);
  return a.key;
}

/**
 * Whether `e` is exactly `key`. `mod` is ⌘ (`metaKey`) on a Mac and Ctrl (`ctrlKey`) elsewhere,
 * where the Meta (Windows) key must be up. An explicit `ctrl` modifier keeps its meaning on a Mac only.
 */
export function matches(e: KeyboardEvent, key: string): boolean {
  const parts = key.split("+");
  const name = parts.pop()!;
  const has = (m: string) => parts.includes(m);
  if (e.shiftKey !== has("shift") || e.altKey !== has("alt") || modPressed(e) !== has("mod")) return false;
  if (platform() === "mac" ? e.ctrlKey !== has("ctrl") : e.metaKey) return false;
  return e.key.toLowerCase() === name;
}

// Inputs that take no text: a key pressed on them is not typing (Esc on a focused checkbox closes the view).
const NON_TEXT_INPUTS = new Set(["checkbox", "radio", "button", "submit", "reset", "range", "color", "file", "image"]);

/** Whether `target` is where text goes: a text input, a textarea, a select or an editable element. */
export function isTyping(target: EventTarget | null): boolean {
  if (!(target instanceof Element)) return false;
  if (target instanceof HTMLInputElement) return !NON_TEXT_INPUTS.has(target.type);
  if (target instanceof HTMLTextAreaElement || target instanceof HTMLSelectElement) return true;
  // `isContentEditable` is not in jsdom; the attribute check covers the editor's nested nodes too.
  return target.closest('[contenteditable]:not([contenteditable="false"])') !== null;
}

const MAC_SYMBOLS: Record<string, string> = { mod: "⌘", shift: "⇧", alt: "⌥", ctrl: "⌃", escape: "Esc", enter: "⏎" };
const OTHER_NAMES: Record<string, string> = { mod: "Ctrl", shift: "Shift", alt: "Alt", ctrl: "Ctrl", escape: "Esc", enter: "Enter" };

/** `mod+shift+f` → `⌘⇧F` on a Mac, `Ctrl+Shift+F` elsewhere. */
export function formatKey(key: string): string {
  const mac = platform() === "mac";
  const names = mac ? MAC_SYMBOLS : OTHER_NAMES;
  return key
    .split("+")
    .map((p) => names[p] ?? p.toUpperCase())
    .join(mac ? "" : "+");
}

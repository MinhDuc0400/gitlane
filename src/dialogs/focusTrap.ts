import type { KeyboardEvent } from "react";

const FOCUSABLE =
  'button:not([disabled]), input:not([disabled]), textarea:not([disabled]), select:not([disabled]), a[href], [tabindex]:not([tabindex="-1"])';

/**
 * A modal's `onKeyDown` part that keeps Tab and Shift+Tab inside `container`: Tab from its last
 * control goes to its first, Shift+Tab from the first to the last. Tab between the others is
 * left to the browser.
 */
export function trapTab(e: KeyboardEvent, container: HTMLElement | null) {
  if (e.key !== "Tab" || !container) return;
  const items = [...container.querySelectorAll<HTMLElement>(FOCUSABLE)];
  if (items.length === 0) return;
  const first = items[0];
  const last = items[items.length - 1];
  const at = document.activeElement;
  const inside = at instanceof Node && container.contains(at) && at !== container;
  if (e.shiftKey ? at === first || !inside : at === last || !inside) {
    e.preventDefault();
    (e.shiftKey ? last : first).focus();
  }
}

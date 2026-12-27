"use client";

import { useEffect, type RefObject } from "react";

const FOCUSABLE =
  'a[href], button:not([disabled]), input:not([disabled]):not([type="hidden"]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

/** Open dialogs, innermost last: only the one on top holds Tab (a confirmation on top of a dialog, for example). */
const stack: HTMLElement[] = [];

/** Is this dialog the one on top? Escape and Tab are for that one only. */
export function isTopDialog(root: HTMLElement | null): boolean {
  return root !== null && stack[stack.length - 1] === root;
}

export function focusableIn(root: HTMLElement): HTMLElement[] {
  return Array.from(root.querySelectorAll<HTMLElement>(FOCUSABLE)).filter(
    (element) => element.getClientRects().length > 0 && getComputedStyle(element).visibility !== "hidden",
  );
}

/** Where Tab or Shift+Tab goes from `current` inside `items`, or null to let the browser move focus. */
export function nextTrapTarget<T>(items: T[], current: T | null, backwards: boolean, inside: boolean): T | null {
  if (items.length === 0) return null;
  if (!inside || current === null) return backwards ? items[items.length - 1] : items[0];
  const at = items.indexOf(current);
  if (backwards && at <= 0) return items[items.length - 1];
  if (!backwards && at === items.length - 1) return items[0];
  return null;
}

/**
 * Keeps keyboard focus inside a dialog while it is open and gives it back to what opened it when it closes.
 * Tab and Shift+Tab wrap around; if nothing in the dialog has focus yet, focus moves in.
 */
export function useFocusTrap(ref: RefObject<HTMLElement | null>, active = true) {
  useEffect(() => {
    const root = ref.current;
    if (!active || !root) return;
    stack.push(root);
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    if (!root.contains(document.activeElement)) {
      const first = focusableIn(root)[0];
      (first ?? root).focus({ preventScroll: true });
    }
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Tab" || !isTopDialog(root)) return;
      const items = focusableIn(root);
      if (items.length === 0) {
        event.preventDefault();
        root.focus({ preventScroll: true });
        return;
      }
      const current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
      const target = nextTrapTarget(items, current, event.shiftKey, current !== null && root.contains(current));
      if (target) {
        event.preventDefault();
        target.focus({ preventScroll: true });
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => {
      window.removeEventListener("keydown", onKey, true);
      const at = stack.lastIndexOf(root);
      if (at >= 0) stack.splice(at, 1);
      // Give focus back, unless something else on the page already took it.
      const now = document.activeElement;
      if (opener && opener.isConnected && (now === document.body || now === null || !document.contains(now) || root.contains(now))) {
        opener.focus({ preventScroll: true });
      }
    };
  }, [ref, active]);
}

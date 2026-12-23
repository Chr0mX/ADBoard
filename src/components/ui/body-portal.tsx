"use client";

import { createPortal } from "react-dom";
import type { ReactNode } from "react";

/**
 * Shows an overlay (dialog, menu) on the document body instead of inside the page.
 * The phone app's bottom navigation sits in its own stacking layer, so a `fixed` dialog rendered inside the page can
 * never rise above it: its buttons were half hidden behind the tab bar. On the body there is nothing above it.
 */
export function BodyPortal({ children }: { children: ReactNode }) {
  if (typeof document === "undefined") return null;
  return createPortal(children, document.body);
}

/**
 * Props for an overlay's root element. Inside the phone app, the text sizes, touch minimums and keyboard handling are
 * scoped to `[data-m-app]` and `[data-m-sheet]`; an overlay moved to the body needs the second to look the same.
 * Elsewhere (the desktop page) it adds nothing.
 */
export function phoneSheetProps(): { "data-m-sheet"?: string } {
  if (typeof document === "undefined") return {};
  return document.querySelector("[data-m-app]") ? { "data-m-sheet": "dialog" } : {};
}

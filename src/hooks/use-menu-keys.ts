"use client";

import { useEffect, useRef, type RefObject } from "react";
import { focusableIn } from "@/hooks/use-focus-trap";
import { indexByLetter, nextIndex } from "@/lib/ui/roving";

/**
 * Keyboard for a popup menu. Focus goes to the first item when it opens; the arrows, Home, End and letters move between
 * items; Escape and Tab close it; focus goes back to what opened it. `active` is false while a dialog the menu opened is
 * on top: the dialog then has the keyboard.
 */
export function useMenuKeys(ref: RefObject<HTMLElement | null>, onClose: () => void, active = true) {
  const latest = useRef({ onClose, active });
  useEffect(() => {
    latest.current = { onClose, active };
  });

  useEffect(() => {
    const menu = ref.current;
    if (!menu) return;
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    const items = () => focusableIn(menu).filter((element) => element.getAttribute("role") === "menuitem");
    items()[0]?.focus({ preventScroll: true });
    const onKey = (event: KeyboardEvent) => {
      if (!latest.current.active) return;
      if (event.key === "Escape" || event.key === "Tab") {
        // Capture phase: close the menu instead of sending the key to the phone.
        event.preventDefault();
        event.stopPropagation();
        latest.current.onClose();
        return;
      }
      if (event.ctrlKey || event.metaKey || event.altKey) return;
      const list = items();
      const current = list.indexOf(document.activeElement as HTMLElement);
      if (current < 0 && !menu.contains(document.activeElement) && document.activeElement !== document.body) return;
      const next = nextIndex(event.key, current, list.length) ?? indexByLetter(event.key, list.map((item) => item.textContent ?? ""), current);
      if (next === null) return;
      event.preventDefault();
      event.stopPropagation();
      list[next].focus();
    };
    window.addEventListener("keydown", onKey, true);
    return () => {
      window.removeEventListener("keydown", onKey, true);
      const now = document.activeElement;
      // Give focus back, unless something else on the page already took it.
      if (opener?.isConnected && (now === null || now === document.body || !document.contains(now) || menu.contains(now))) {
        opener.focus({ preventScroll: true });
      }
    };
  }, [ref]);
}

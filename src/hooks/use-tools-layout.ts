"use client";

import { useCallback, useState, useSyncExternalStore } from "react";
import { useStoredString } from "@/hooks/use-stored-flag";
import {
  TOOLS_LAYOUT_KEY,
  TOOLS_OPEN_KEY,
  parseToolsLayout,
  toolsOpenByDefault,
  type ToolsLayout,
} from "@/lib/ui/tools-layout";

/** Rail or bottom panel, remembered per browser. Shared by the Tools chrome and Settings. */
export function useToolsLayout() {
  const [raw, setRaw] = useStoredString(TOOLS_LAYOUT_KEY);
  const setLayout = useCallback((next: ToolsLayout) => setRaw(next), [setRaw]);
  return [parseToolsLayout(raw), setLayout] as const;
}

const openListeners = new Set<() => void>();
function subscribeOpen(onChange: () => void) {
  openListeners.add(onChange);
  return () => openListeners.delete(onChange);
}
function readOpen() {
  try {
    return sessionStorage.getItem(TOOLS_OPEN_KEY);
  } catch {
    return null;
  }
}

/** Shown or folded, for this browser tab. Until the person chooses, the layout's default holds. */
export function useToolsOpen(layout: ToolsLayout) {
  // Read once: turning the phone must not fold or unfold anything by itself.
  const [firstHeight] = useState(() => (typeof window === "undefined" ? 0 : window.innerHeight));
  const stored = useSyncExternalStore(subscribeOpen, readOpen, () => null);
  const open = stored === "1" || (stored !== "0" && toolsOpenByDefault(layout, firstHeight));
  const setOpen = useCallback((next: boolean) => {
    try {
      sessionStorage.setItem(TOOLS_OPEN_KEY, next ? "1" : "0");
    } catch {
      // private mode
    }
    openListeners.forEach((listener) => listener());
  }, []);
  return [open, setOpen] as const;
}

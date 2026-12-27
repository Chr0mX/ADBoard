"use client";

import { useEffect, useRef } from "react";
import { createSheetHistory, type SheetHistory } from "@/lib/ui/sheet-history";

/** In `history.state`, beside what Next keeps there: how many sheets are open at this entry. */
const DEPTH = "adboardSheets";

let sheets: SheetHistory | null = null;

function sheetHistory(): SheetHistory {
  if (!sheets) {
    const created = createSheetHistory({
      depth: () => Number((window.history.state as Record<string, unknown> | null)?.[DEPTH]) || 0,
      push: (depth) => window.history.pushState({ [DEPTH]: depth }, ""),
      back: (steps) => window.history.go(-steps),
      later: (run) => void window.setTimeout(run, 0),
    });
    window.addEventListener("popstate", () => created.moved());
    sheets = created;
  }
  return sheets;
}

/**
 * In the phone app, Back closes this sheet, dialog or menu instead of leaving the page. On the desktop page Back keeps
 * its usual meaning.
 */
export function useBackCloses(onClose: () => void, enabled = true) {
  const latest = useRef(onClose);
  useEffect(() => {
    latest.current = onClose;
  });
  useEffect(() => {
    if (!enabled || !document.querySelector("[data-m-app]")) return;
    return sheetHistory().opened(() => latest.current());
  }, [enabled]);
}

/** For the phone app's shell: tidy up after a reload, and say how to open another address (see `leaving`). */
export function useSheetHistoryStart() {
  useEffect(() => sheetHistory().started(), []);
}

/** The page is about to change its address: true when it must replace the open sheet's entry. */
export function sheetIsLeaving(): boolean {
  return sheetHistory().leaving();
}

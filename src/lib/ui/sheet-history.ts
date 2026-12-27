/**
 * Browser Back (Android's Back button, the iPhone's edge swipe) closes the open sheet of the phone app instead of
 * leaving the page.
 *
 * Every open sheet is worth one history entry on the same address. The entry itself stores how many sheets are open at
 * it, so the count survives a reload. Opening and closing settle a moment later, together: a sheet replaced by another
 * in one tap changes nothing.
 *
 * Pure (the browser's history is passed in): runs under `node --test`.
 */
export interface HistoryPort {
  /** Sheets open at the current entry (0 on an ordinary one). */
  depth(): number;
  /** Add an entry for the same address with `depth` sheets. */
  push(depth: number): void;
  back(steps: number): void;
  /** Run soon, after the page has finished its current change. */
  later(run: () => void): void;
}

export interface SheetHistory {
  /** A sheet opened. `close` is called when Back is pressed; call the returned function when the sheet is gone. */
  opened(close: () => void): () => void;
  /** The page loaded: skip an entry marked by a sheet that is not open any more. */
  started(): void;
  /** The browser moved to another entry (a `popstate` event). */
  moved(): void;
  /**
   * The page is about to go to another address. While a sheet is open that must replace the sheet's entry, not add one
   * after it: returns true then, and leaves the history alone until the new address is there.
   */
  leaving(): boolean;
}

export function createSheetHistory(port: HistoryPort): SheetHistory {
  const sheets: Array<{ close: () => void }> = [];
  let planned = false;
  let left = false;

  const settle = () => {
    planned = false;
    const at = port.depth();
    // The entry of a sheet that closed because the page is moving on is being replaced: going back now would undo that.
    if (left && at > 0) return;
    left = false;
    if (sheets.length > at) for (let depth = at + 1; depth <= sheets.length; depth++) port.push(depth);
    else if (sheets.length < at) port.back(at - sheets.length);
  };
  const plan = () => {
    if (planned) return;
    planned = true;
    port.later(settle);
  };

  return {
    opened(close) {
      const sheet = { close };
      sheets.push(sheet);
      plan();
      return () => {
        const at = sheets.indexOf(sheet);
        if (at < 0) return;
        sheets.splice(at, 1);
        plan();
      };
    },
    started: plan,
    moved() {
      left = false;
      // Back past one or more sheets: the top one closes first.
      for (const sheet of sheets.slice(port.depth()).reverse()) sheet.close();
      // A sheet that stayed open gets its entry back; an entry whose sheet is long gone is skipped.
      plan();
    },
    leaving() {
      left = port.depth() > 0;
      return left;
    },
  };
}

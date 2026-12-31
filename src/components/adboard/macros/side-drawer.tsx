"use client";

import { useEffect, useId, useRef, type ReactNode } from "react";
import { X } from "lucide-react";
import { isTopDialog, useFocusTrap } from "@/hooks/use-focus-trap";
import { BodyPortal } from "@/components/ui/body-portal";

/** What a form opens in: `SideDrawer` on the desktop page, `BottomSheet` in the phone app. */
export type SheetProps = { title: string; onClose: () => void; children: ReactNode; dataSheet?: string };

/** A panel at the right edge of the desktop page. Escape, the backdrop and Close shut it; focus goes back to its opener. */
export function SideDrawer({ title, onClose, children, dataSheet }: SheetProps) {
  const panel = useRef<HTMLDivElement>(null);
  const titleId = useId();
  useFocusTrap(panel);
  const latest = useRef(onClose);
  useEffect(() => {
    latest.current = onClose;
  });
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      // Not while a question asked from in here is on top.
      if (event.key === "Escape" && isTopDialog(panel.current)) latest.current();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
  return (
    <BodyPortal>
      <div className="fixed inset-0 z-[var(--z-modal)] flex justify-end" data-side-drawer={dataSheet ?? ""}>
        <button type="button" aria-label={`Close ${title}`} tabIndex={-1} className="absolute inset-0 bg-black/40" onClick={onClose} />
        <div
          ref={panel}
          role="dialog"
          aria-modal="true"
          aria-labelledby={titleId}
          tabIndex={-1}
          className="relative flex h-full w-full max-w-lg flex-col gap-4 overflow-y-auto border-l border-[var(--pc-line)] bg-[var(--pc-paper)] px-5 pt-4 outline-none"
        >
          <div className="flex shrink-0 items-center justify-between gap-2">
            <h2 id={titleId} className="t-heading text-[var(--pc-ink)]">
              {title}
            </h2>
            <button
              type="button"
              onClick={onClose}
              aria-label={`Close ${title}`}
              className="inline-flex size-11 items-center justify-center rounded-xl border border-[var(--pc-line)] text-[var(--pc-ink)]"
            >
              <X className="size-4" aria-hidden />
            </button>
          </div>
          {children}
        </div>
      </div>
    </BodyPortal>
  );
}

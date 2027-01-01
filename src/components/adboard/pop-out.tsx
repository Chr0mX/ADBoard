"use client";

import { PictureInPicture2 } from "lucide-react";
import { useState } from "react";
import { cn } from "@/lib/utils";

/** Pop out, as every control that has it shows it: the pinned tool, Tools, More tools and the phone app's top row. */
export interface PopOutModel {
  /** A window floats now. */
  active: boolean;
  /** Nothing to press for: the phone is offline or its first picture has not come. */
  disabled: boolean;
  /** Why it is disabled, in a word or two, or "". */
  waiting: string;
  /** Its accessible name, with the phone's. */
  label: string;
  toggle: () => void;
}

export function popOutModel(input: { name: string; active: boolean; ready: boolean; offline: boolean; toggle: () => void }): PopOutModel {
  const { name, active, ready, offline, toggle } = input;
  const waiting = active ? "" : offline ? "Offline" : ready ? "" : "No picture yet";
  return { active, disabled: waiting !== "", waiting, label: `${active ? "Exit pop out" : "Pop out (always on top)"}${name ? `: ${name}` : ""}`, toggle };
}

/** The phone app's button, in the row above the phone. */
export function PopOutButton({ popOut }: { popOut: PopOutModel }) {
  return (
    <button
      type="button"
      aria-pressed={popOut.active}
      aria-label={popOut.waiting ? `${popOut.label}. ${popOut.waiting}` : popOut.label}
      disabled={popOut.disabled}
      onClick={popOut.toggle}
      data-active={popOut.active}
      className="pc-toggle pc-toggle-md min-h-11 shrink-0 gap-1.5 px-2.5 text-xs"
      data-pop-out-button
    >
      <PictureInPicture2 className="size-4 shrink-0" aria-hidden />
      <span className="flex flex-col items-start leading-tight">
        {popOut.active ? "Exit pop out" : "Pop out"}
        {popOut.waiting && <span className="text-meta">{popOut.waiting}</span>}
      </span>
    </button>
  );
}

export const VIEW_ONLY_NOTICE = "View-only window — taps and swipes stay inside ADBoard.";
export const IOS_NOTICE = "On iPhone, switching to another app may pause live canvas frames — keep ADBoard open in Safari or a tab if it freezes.";

/** While the system's window floats: what it can do. And why it did not open, when it did not. */
export function PopOutNotice({ name, active, ios, error, onExit, onClearError }: { name: string; active: boolean; ios: boolean; error: string | null; onExit: () => void; onClearError: () => void }) {
  const [hidden, setHidden] = useState(false);
  if (!active && hidden) setHidden(false);
  if (!active && !error) return null;
  if (active && hidden) return null;
  const button = "min-h-11 shrink-0 px-2 text-sm font-medium text-[var(--pc-accent)]";
  return (
    <div
      role="status"
      data-pop-out-notice={active ? "active" : "error"}
      className="mx-auto flex w-full max-w-lg items-center gap-1 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)] py-1 pl-3 pr-1 text-meta leading-snug text-[var(--pc-muted)]"
    >
      <p className={cn("min-w-0 flex-1 [overflow-wrap:anywhere]", !active && "text-[var(--pc-warn)]")}>
        {active ? (
          <>
            <span className="font-medium text-[var(--pc-ink)]">{name} is popped out.</span> {VIEW_ONLY_NOTICE}
            {ios && ` ${IOS_NOTICE}`}
          </>
        ) : (
          error
        )}
      </p>
      {active && (
        <button type="button" className={button} onClick={onExit} aria-label={`Exit pop out of ${name}`}>
          Exit
        </button>
      )}
      <button type="button" className={button} onClick={() => (active ? setHidden(true) : onClearError())} aria-label="Hide the pop-out message">
        Hide
      </button>
    </div>
  );
}

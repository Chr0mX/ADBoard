"use client";

import { PictureInPicture2 } from "lucide-react";
import { useState } from "react";
import { copyText } from "@/lib/ui/copy-text";
import { inSafari, popOutAddress } from "@/lib/ui/pop-out-link";
import { cn } from "@/lib/utils";

/** Pop out, as every control that has it shows it: the pinned tool, Tools and More tools. */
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
  return { active, disabled: waiting !== "", waiting, label: `${active ? "Exit pop out" : "Pop out (always on top)"}${name ? `: ${name}` : ""}${waiting ? `. ${waiting}` : ""}`, toggle };
}

export const VIEW_ONLY_NOTICE = "View-only window — taps and swipes stay inside ADBoard.";
export const IOS_NOTICE = "On iPhone, switching to another app may pause live canvas frames — keep ADBoard open in Safari or a tab if it freezes.";

/** While the system's window floats: what it can do. And why it did not open, when it did not. */
export function PopOutNotice({ name, active, ios, error, address, onExit, onClearError }: { name: string; active: boolean; ios: boolean; error: string | null; /** To open by hand, when Safari did not. */ address?: string; onExit: () => void; onClearError: () => void }) {
  const [hidden, setHidden] = useState(false);
  const [copied, setCopied] = useState<"" | "Copied" | "Not copied">("");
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
        {!active && address && <span className="mt-1 block text-[var(--pc-ink)] select-text">{address}</span>}
      </p>
      {!active && address && (
        <button type="button" className={button} aria-label="Copy the address for Safari" onClick={() => void copyText(address).then(() => setCopied("Copied"), () => setCopied("Not copied"))}>
          {copied || "Copy"}
        </button>
      )}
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

/**
 * Open Safari at this phone, from the tap itself. Returns the address and what to say: Safari is then in front, and this
 * is what the person finds on coming back, or at once when nothing opened.
 */
export function continueInSafari(deviceId: string): { text: string; address: string } {
  const address = popOutAddress(window.location.origin, deviceId);
  const link = inSafari(address);
  if (!link) return { text: "iOS does not allow Pop out in installed apps. Open this address in Safari:", address };
  const a = document.createElement("a");
  a.href = link;
  document.body.appendChild(a);
  a.click();
  a.remove();
  return { text: "iOS does not allow Pop out in installed apps, so ADBoard continues in Safari. If Safari did not open, open this address there:", address };
}

/** The second tap, in Safari: one large button over the phone that was asked for. */
export function PopOutPrompt({ popOut, name, error, onClose }: { popOut: PopOutModel | null; name: string; error: string | null; onClose: () => void }) {
  const ready = popOut !== null && !popOut.disabled;
  return (
    <div role="group" aria-label="Pop out" data-pop-out-prompt={popOut ? (ready ? "ready" : "waiting") : "missing"} className="absolute inset-0 z-40 flex flex-col gap-3 bg-[var(--pc-paper)]/90 p-4">
      {popOut ? (
        <button
          type="button"
          disabled={!ready}
          onClick={popOut.toggle}
          aria-label={popOut.label}
          className="pc-toggle flex min-h-44 w-full flex-1 flex-col items-center justify-center gap-3 px-4 text-center"
          data-active={ready}
        >
          <PictureInPicture2 className="size-12" aria-hidden />
          <span className="text-xl font-semibold">{ready ? "Tap to pop out" : popOut.waiting === "Offline" ? `${name} is offline` : "Waiting for the picture…"}</span>
          <span className="text-sm [overflow-wrap:anywhere]">{ready ? `${name} floats above your other apps. Keep this tab open.` : `${name} can pop out as soon as its picture is here.`}</span>
        </button>
      ) : (
        <p className="flex flex-1 items-center justify-center text-center text-sm text-[var(--pc-ink)]">The phone to pop out is not here. It may be disconnected, or not yours to see with this account.</p>
      )}
      {error && (
        <p role="alert" className="text-center text-sm text-[var(--pc-warn)]">
          {error}
        </p>
      )}
      <button type="button" className="min-h-11 self-center px-4 text-sm font-medium text-[var(--pc-accent)]" onClick={onClose}>
        {popOut ? "Not now" : "Close"}
      </button>
    </div>
  );
}

"use client";

import { ConfirmDialog } from "@/components/adboard/desk/bits";

/**
 * Asks before closing virtual displays: whatever runs on them ends with them, unless they were added to keep their
 * apps (`kept`: how many of them).
 */
export function CloseDisplaysDialog({
  names,
  kept = 0,
  busy,
  onCancel,
  onConfirm,
}: {
  names: string[];
  kept?: number;
  busy?: boolean;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  const one = names.length === 1;
  return (
    <ConfirmDialog
      title={one ? `Close ${names[0]}?` : `Close all ${names.length} virtual displays?`}
      body={
        <div className="flex flex-col gap-2 [overflow-wrap:anywhere]">
          {!one && <p>{names.join(", ")}</p>}
          {kept < names.length && (
            <p>
              The apps on {one ? "it" : kept > 0 ? `${names.length - kept} of them` : "them"} close too, and anything unsaved in them is lost.
              {kept === 0 && <> The phone&apos;s own screen is not touched.</>}
            </p>
          )}
          {kept > 0 && (
            <p>
              The apps on {one ? "it" : kept < names.length ? `the other ${kept}` : "them"} move to the phone&apos;s own screen.
            </p>
          )}
        </div>
      }
      confirmLabel={one ? "Close display" : "Close all"}
      busy={busy}
      onCancel={onCancel}
      onConfirm={onConfirm}
    />
  );
}

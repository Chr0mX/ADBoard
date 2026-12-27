"use client";

import { ConfirmDialog } from "@/components/adboard/desk/bits";

/** Asks before closing virtual displays: whatever runs on them ends with them. */
export function CloseDisplaysDialog({
  names,
  busy,
  onCancel,
  onConfirm,
}: {
  names: string[];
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
          <p>The apps on {one ? "it" : "them"} close too, and anything unsaved in them is lost. The phone&apos;s own screen is not touched.</p>
        </div>
      }
      confirmLabel={one ? "Close display" : "Close all"}
      busy={busy}
      onCancel={onCancel}
      onConfirm={onConfirm}
    />
  );
}

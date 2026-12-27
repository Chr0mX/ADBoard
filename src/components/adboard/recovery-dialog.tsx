"use client";

import { ConfirmDialog } from "@/components/adboard/desk/bits";
import type { Device } from "@/lib/devices/types";
import { displayWarning } from "@/lib/devices/virtual-display";
import { recoveryCopy } from "@/lib/ui/phone-recovery";

/** Asks before Reconnect video and Restart ADB, with the phones and what is interrupted on them. */
export function RecoveryDialog({
  reconnect,
  restartAdb,
  leftOut = null,
  busy,
  onCancel,
  onConfirm,
}: {
  reconnect?: Device[];
  restartAdb?: Device[];
  /** A line about phones that were picked but are left out. */
  leftOut?: string | null;
  busy?: boolean;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  const copy = recoveryCopy({ reconnect, restartAdb });
  const lines = [...copy.lines, displayWarning("reconnect", reconnect ?? []), displayWarning("restartAdb", restartAdb ?? []), leftOut].filter(
    (line) => line !== null,
  );
  return (
    <ConfirmDialog
      title={copy.title}
      body={lines.map((line) => (
        <p key={line} className="mt-2 [overflow-wrap:anywhere] first:mt-0">
          {line}
        </p>
      ))}
      confirmLabel={copy.confirmLabel}
      busy={busy}
      onCancel={onCancel}
      onConfirm={onConfirm}
    />
  );
}

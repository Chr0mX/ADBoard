"use client";

import { useState } from "react";
import { ConfirmDialog } from "@/components/adboard/desk/bits";
import { canAdminister } from "@/lib/access/access-core";
import { devicesClient } from "@/lib/api/client";
import { OWN_SIZE, resizeCopy, resizeTargets, type PhoneSize, type ResizeScope } from "@/lib/devices/display-size";
import type { Device } from "@/lib/devices/types";
import { allFailed, failureText } from "@/lib/ui/op-results";

/**
 * Asks, then changes the screen size of phones. The one path for "Phone display size & DPI" and for a macro's "Set this
 * macro's phones to", so both say whose screens change and treat a refusal the same way.
 */
export function ResizePhonesDialog({
  scope,
  devices,
  size,
  onClose,
  onDone,
}: {
  scope: ResizeScope;
  /** Everything the choice covers; what cannot be resized is left out and named. */
  devices: Device[];
  size: PhoneSize;
  onClose: () => void;
  /** `changed`: at least one phone took the size. */
  onDone: (outcome: { changed: boolean; note: string }) => void;
}) {
  const [busy, setBusy] = useState(false);
  const { phones, skipped } = resizeTargets(devices, canAdminister);
  const copy = resizeCopy(scope, size, phones, skipped);

  const run = async () => {
    setBusy(true);
    try {
      const { results } = await devicesClient.runCommand(phones, "displaySize", size.arg);
      const which = phones.length === 1 ? phones[0].name : `${phones.length} phones`;
      onDone({
        changed: !allFailed(results),
        note:
          failureText(results) ||
          (size.arg === OWN_SIZE ? `${which}: back to their own screen size.` : `${which} set to ${size.label}. Streams restart on the new size.`),
      });
    } catch (error) {
      onDone({ changed: false, note: error instanceof Error ? error.message : "Could not set the screen size" });
    } finally {
      onClose();
    }
  };

  return (
    <ConfirmDialog
      title={copy.title}
      body={copy.lines.map((line) => (
        <p key={line} className="mt-2 [overflow-wrap:anywhere] first:mt-0">
          {line}
        </p>
      ))}
      confirmLabel={size.arg === OWN_SIZE ? "Put back" : "Change size"}
      busy={busy || phones.length === 0}
      onCancel={onClose}
      onConfirm={() => void run()}
    />
  );
}

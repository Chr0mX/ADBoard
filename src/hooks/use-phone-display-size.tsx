"use client";

import { useState } from "react";
import { ResizePhonesDialog } from "@/components/adboard/resize-phones-dialog";
import { useStoredString } from "@/hooks/use-stored-flag";
import { canAdminister } from "@/lib/access/access-core";
import { PHONE_SIZES, resizeTargets } from "@/lib/devices/display-size";
import type { Device } from "@/lib/devices/types";

const SIZE_KEY = "adboard-display-size";

/**
 * Phone display size & DPI of every online phone. A choice waits for a yes (`dialog`, which the caller draws): it changes
 * the phones themselves. `chosen` is the last size a phone took from here, not what the phones have now.
 */
export function usePhoneDisplaySize(devices: Device[], onNote: (note: string) => void) {
  const [stored, setStored] = useStoredString(SIZE_KEY);
  const [pendingId, setPendingId] = useState<string | null>(null);
  const pending = PHONE_SIZES.find((size) => size.id === pendingId);
  const { phones, skipped } = resizeTargets(devices, canAdminister);
  return {
    chosen: PHONE_SIZES.find((size) => size.id === stored)?.id ?? "native",
    phones,
    skipped,
    ask: setPendingId,
    dialog: pending ? (
      <ResizePhonesDialog
        scope="all"
        devices={devices}
        size={pending}
        onClose={() => setPendingId(null)}
        onDone={({ changed, note }) => {
          onNote(note);
          // The choice is remembered only if at least one phone took it.
          if (changed) setStored(pending.id);
        }}
      />
    ) : null,
  };
}

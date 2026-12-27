"use client";

import { canAdminister } from "@/lib/access/access-core";
import { useCallback, useEffect, useState, useSyncExternalStore } from "react";
import { devicesClient } from "@/lib/api/client";
import { androidPhones } from "@/lib/devices/phone-kind";
import type { Device } from "@/lib/devices/types";
import { allFailed, failureText, settingFromResults, type OpResult } from "@/lib/ui/op-results";

/*
 * "Stay awake" is device state (`svc power stayon`), so it is read from the
 * phones, not stored in the browser. One shared value per target set keeps
 * the floating Tools toggle and the More tools / Settings toggle in step.
 */
const listeners = new Set<() => void>();
const state = new Map<string, boolean>();
function emit() {
  listeners.forEach((listener) => listener());
}
function keyFor(targets: Device[]) {
  return targets
    .map((d) => d.id)
    .sort()
    .join(",");
}

/** Show what the phones answered. When none did, the switch stays where it was. */
function report(key: string, results: OpResult[]) {
  const on = settingFromResults(results);
  if (on === null) return;
  state.set(key, on);
  emit();
}

/** Read the phones' setting into the shared value (no React state). */
async function readStatus(online: Device[], key: string) {
  try {
    report(key, (await devicesClient.runCommand(online, "stayAwake", "status")).results);
  } catch {
    // Unknown: leave the toggle as it is.
  }
}

export function useStayAwake(targets: Device[]) {
  // Only a phone's Full Admin may change or read this setting, and an iPhone has none.
  const online = androidPhones(targets).filter((d) => d.status === "online" && canAdminister(d));
  const key = keyFor(online);
  const on = useSyncExternalStore(
    (onChange) => {
      listeners.add(onChange);
      return () => listeners.delete(onChange);
    },
    () => state.get(key) ?? false,
    () => false,
  );
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<string | null>(null);

  const run = useCallback(
    async (arg: "on" | "off") => {
      if (online.length === 0) {
        setNote("No online phone");
        return;
      }
      setBusy(true);
      try {
        const { results } = await devicesClient.runCommand(online, "stayAwake", arg);
        report(key, results);
        const failed = failureText(results);
        if (allFailed(results)) {
          setNote(`Stay awake did not change. ${failed}`);
          // A phone may have taken it and failed to confirm it: ask what is true.
          await readStatus(online, key);
        } else if (failed) setNote(`Stay awake did not change on ${failed}`);
        else setNote(arg === "on" ? "Phones stay awake (screen state unchanged)" : "Stay awake off");
      } catch (error) {
        setNote(error instanceof Error ? error.message : "Stay awake failed");
      } finally {
        setBusy(false);
      }
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [key],
  );

  // Read the phones' current setting when the target set changes.
  useEffect(() => {
    if (!key) return;
    void readStatus(online, key);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key]);

  return {
    on,
    busy,
    note,
    clearNote: () => setNote(null),
    setOn: (next: boolean) => void run(next ? "on" : "off"),
    available: online.length > 0,
  };
}

"use client";

import { useEffect, useState, useSyncExternalStore } from "react";
import { devicesClient } from "@/lib/api/client";
import { parsePortrait, portraitNote, portraitTargets, summarizePortrait, type PhonePortrait, type PortraitMode } from "@/lib/devices/force-portrait";
import { portraitPhones } from "@/lib/devices/phone-kind";
import type { Device } from "@/lib/devices/types";
import type { OpResult } from "@/lib/ui/op-results";

/*
 * Force portrait is a setting of the phone, so it is read from the phones and never stored in the browser. One shared
 * value per phone keeps Tools, More tools and Manage in step.
 */
const listeners = new Set<() => void>();
const state = new Map<string, PhonePortrait>();
let version = 0;
/** Counts changes, so that a read that started before one cannot undo what it showed. */
let changes = 0;

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => void listeners.delete(listener);
}

/** Show what the phones answered. A phone that refused keeps what it last confirmed. */
function report(results: readonly OpResult[]) {
  for (const result of results) {
    const now = result.ok ? parsePortrait(result.output) : null;
    if (now && result.deviceId) state.set(result.deviceId, now);
  }
  version += 1;
  listeners.forEach((listener) => listener());
}

export function portraitOf(id: string): PhonePortrait | undefined {
  return state.get(id);
}

/** Read the phones' setting. Phones that cannot be asked keep what was shown. */
export async function readPortrait(chosen: readonly Device[]): Promise<void> {
  const { phones } = portraitTargets(chosen);
  if (phones.length === 0) return;
  const before = changes;
  try {
    const { results } = await devicesClient.runCommand(phones, "forcePortrait", "status");
    if (changes === before) report(results);
  } catch {
    // Unknown: leave the switch as it is.
  }
}

/** Change the phones and show what each of them confirmed. Returns the per-phone answers and what to say. */
export async function changePortrait(chosen: readonly Device[], wanted: PortraitMode): Promise<{ results: OpResult[]; note: string }> {
  const { phones } = portraitTargets(chosen);
  if (phones.length === 0) return { results: [], note: "No online Android phone you are Full Admin of" };
  changes += 1;
  try {
    const { results } = wanted === "off" ? await devicesClient.runCommand(phones, "forcePortrait", "off") : await devicesClient.runCommand(phones, "forcePortrait", "on", wanted);
    report(results);
    // A phone may have taken a part of it: ask the ones that refused what is true.
    const refused = new Set(results.filter((result) => !result.ok).map((result) => result.deviceId));
    await readPortrait(phones.filter((phone) => refused.has(phone.id)));
    return { results, note: portraitNote(wanted, results) };
  } catch (error) {
    const why = error instanceof Error ? error.message : "the request failed";
    await readPortrait(phones);
    return { results: phones.map((phone) => ({ ok: false, deviceId: phone.id, deviceName: phone.name, error: why })), note: `Force portrait did not change: ${why}` };
  }
}

/** Is Force portrait on for any of these phones, as far as known? Only reads what other controls asked. */
export function usePortraitForced(ids: readonly string[]): boolean {
  return useSyncExternalStore(
    subscribe,
    () => ids.some((id) => (state.get(id)?.mode ?? "off") !== "off"),
    () => false,
  );
}

export interface ForcePortraitModel {
  /** There is an Android phone of its own among the targets. Without one the control is not shown. */
  shown: boolean;
  available: boolean;
  on: boolean;
  strict: boolean;
  strictSupported: boolean;
  mixed: string;
  busy: boolean;
  note: string | null;
  /** The phones it changes, for its accessible name. */
  names: string;
  set: (mode: PortraitMode) => void;
}

export function useForcePortrait(targets: Device[]): ForcePortraitModel {
  const { phones } = portraitTargets(targets);
  // Coming online again changes the key, so a phone is read again after a reconnect.
  const key = phones.map((phone) => phone.id).sort().join(",");
  useSyncExternalStore(subscribe, () => version, () => 0);
  const [busy, setBusy] = useState(false);
  const [said, setSaid] = useState<{ key: string; text: string } | null>(null);

  useEffect(() => {
    void readPortrait(phones);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key]);

  return {
    ...summarizePortrait(phones.map((phone) => state.get(phone.id))),
    shown: portraitPhones(targets).length > 0,
    available: phones.length > 0,
    busy,
    // A note is about the phones it was said of.
    note: said?.key === key ? said.text : null,
    names: phones.map((phone) => phone.name).join(", "),
    set: (mode) => {
      setBusy(true);
      setSaid(null);
      void changePortrait(phones, mode)
        .then(({ note }) => setSaid({ key, text: note }))
        .finally(() => setBusy(false));
    },
  };
}

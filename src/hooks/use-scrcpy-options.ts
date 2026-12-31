"use client";

import { allFailed } from "@/lib/ui/op-results";
import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { useDeviceAudio } from "@/hooks/use-device-audio";
import { useDeskOptional } from "@/components/adboard/desk/desk-context";
import { canAdminister } from "@/lib/access/access-core";
import { isIphone } from "@/lib/devices/phone-kind";
import {
  postScrcpyOptions,
  type ScrcpyOptionsPayload,
} from "@/lib/scrcpy/client";
import { CUSTOM_DEFAULTS, SCRCPY_QUALITIES } from "@/lib/scrcpy/stream-settings";

function num(value: unknown, fallback: number) {
  return typeof value === "number" && Number.isFinite(value) && value >= 0 ? value : fallback;
}

const STORAGE_KEY = "adboard-scrcpy";
const DEFAULTS: ScrcpyOptionsPayload = {
  quality: "balanced",
  audio: false,
  screenOff: false,
  maxSize: 1280,
  videoBitRate: 4_000_000,
  maxFps: 30,
  codec: "h264",
};

const listeners = new Set<() => void>();
let cachedRaw = "\0";
let cachedOpts = DEFAULTS;

function parseOpts(raw: string | null): ScrcpyOptionsPayload {
  if (!raw) return DEFAULTS;
  try {
    const value = JSON.parse(raw) as Partial<ScrcpyOptionsPayload>;
    const quality = SCRCPY_QUALITIES.includes(value.quality as (typeof SCRCPY_QUALITIES)[number])
      ? (value.quality as string)
      : "balanced";
    return {
      quality,
      audio: value.audio === true,
      screenOff: value.screenOff === true,
      maxSize: num(value.maxSize, CUSTOM_DEFAULTS.maxSize),
      videoBitRate: num(value.videoBitRate, CUSTOM_DEFAULTS.videoBitRate),
      maxFps: num(value.maxFps, CUSTOM_DEFAULTS.maxFps),
      codec: value.codec === "h265" ? "h265" : "h264",
    };
  } catch {
    return DEFAULTS;
  }
}

function readOpts(): ScrcpyOptionsPayload {
  let raw = "";
  try {
    raw = localStorage.getItem(STORAGE_KEY) ?? "";
  } catch {
    raw = "";
  }
  if (raw === cachedRaw) return cachedOpts;
  cachedRaw = raw;
  cachedOpts = parseOpts(raw || null);
  return cachedOpts;
}

function writeOpts(next: ScrcpyOptionsPayload) {
  const raw = JSON.stringify(next);
  try {
    localStorage.setItem(STORAGE_KEY, raw);
  } catch {
    // private mode
  }
  cachedRaw = raw;
  cachedOpts = next;
  listeners.forEach((listener) => listener());
}

/** Update the shared options without posting (the caller already applied them). */
export function patchScrcpyOptions(patch: Partial<ScrcpyOptionsPayload>) {
  writeOpts({ ...readOpts(), ...patch });
}

function firstError(results: { ok: boolean; error?: string | null }[] | undefined) {
  return results?.find((result) => !result.ok)?.error || "";
}

/** Shared scrcpy quality / audio / screen-off state for docked and floating chrome. */
export function useScrcpyOptions({
  targetIds,
  serial,
  disabled,
}: {
  targetIds: string[];
  serial: string | null;
  disabled?: boolean;
}) {
  const options = useSyncExternalStore(
    (onChange) => {
      listeners.add(onChange);
      return () => listeners.delete(onChange);
    },
    readOpts,
    () => DEFAULTS,
  );
  const [note, setNote] = useState<string | null>(null);
  const audio = useDeviceAudio(serial, options.audio && !disabled);
  const desk = useDeskOptional();
  const phoneOf = (id: string) => desk?.devices.find((device) => device.id === id);
  // An iPhone has no scrcpy: these options would only restart its picture.
  const androidIds = targetIds.filter((id) => !isIphone(phoneOf(id)));
  // Stream settings are for a phone's Full Admin: never ask the agent to change them on a phone this person may only watch or drive.
  const adminIds = androidIds.filter((id) => canAdminister(phoneOf(id)));
  const ids = adminIds.join(",");
  const syncedIds = useRef("");

  useEffect(() => {
    if (!ids || syncedIds.current === ids) return;
    syncedIds.current = ids;
    void postScrcpyOptions(ids.split(","), options).catch(() => {});
  }, [ids, options]);

  /** False when no phone took it, and everything is back as it was. */
  const apply = async (next: ScrcpyOptionsPayload): Promise<boolean> => {
    const prev = options;
    writeOpts(next);
    if (androidIds.length === 0) return true;
    try {
      const result = await postScrcpyOptions(androidIds, next);
      const error = firstError(result.results);
      if (allFailed(result.results)) {
        // No phone took the change: put the switch back instead of showing a state nothing is in.
        writeOpts(prev);
        setNote(error || "No phone accepted the change");
        return false;
      } else if (error) setNote(error);
      else if (result.restarted && result.restarted.length > 0) {
        setNote("Stream restarted for the new setting.");
      } else if (next.screenOff !== prev.screenOff) {
        setNote(next.screenOff ? "Device screen off. The mirror stays on." : "Device screen on.");
      } else setNote(null);
      return true;
    } catch (err) {
      writeOpts(prev);
      setNote(err instanceof Error ? err.message : "Could not update scrcpy");
      return false;
    }
  };

  const audioNote =
    options.audio && audio.note && audio.note !== "opus" ? audio.note : null;
  const audioError = options.audio && audio.stream === "error" ? audioNote : null;

  return {
    options,
    apply,
    note,
    setNote,
    audio,
    audioNote,
    audioError,
    defaults: DEFAULTS,
  };
}

export { firstError };

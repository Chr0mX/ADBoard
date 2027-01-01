"use client";

import { useCallback, useEffect, useState, useSyncExternalStore } from "react";
import { CanvasPip, NO_PICTURE, isIosWebkit, pipSupport, type PipMode } from "@/lib/ui/video-pip";
import { readStandalone } from "@/lib/pwa/standalone";
import { videoCanvas } from "@/lib/video/hub";

/*
 * "Pop out" in the system's picture-in-picture window, for the phone on screen: its big picture or its tile in the grid,
 * whichever is shown (see `@/lib/ui/video-pip`).
 */

/** A phone that drops out comes back within seconds, and on an iPhone a closed window needs another tap. */
const OFFLINE_CLOSE_MS = 10_000;

let known: { mode: PipMode; reason: string; ios: boolean } | null = null;
function support() {
  known ??= { ...pipSupport(document.createElement("video")), ios: isIosWebkit() };
  return known;
}
const UNKNOWN = { mode: "unsupported" as PipMode, reason: "", ios: false };
const never = () => () => {};

/** What this browser can do; "unsupported" while the page is made ready. */
export function usePipSupport() {
  return useSyncExternalStore(never, support, () => UNKNOWN);
}

function everyHalfSecond(onChange: () => void) {
  const timer = setInterval(onChange, 500);
  return () => clearInterval(timer);
}

export function usePictureInPicture(serial: string | null, offline: boolean) {
  const { mode, reason, ios } = usePipSupport();
  const source = useCallback(() => (serial ? videoCanvas(serial) : null), [serial]);
  // One for each phone: another phone closes the window instead of changing what is in it.
  const [held, setHeld] = useState(() => ({ source, pip: new CanvasPip(source) }));
  let pip = held.pip;
  if (held.source !== source) {
    pip = new CanvasPip(source);
    setHeld({ source, pip });
  }
  useEffect(() => () => pip.destroy(), [pip]);

  const active = useSyncExternalStore(pip.subscribe, pip.isActive, () => false);
  // A canvas counts only once a picture was drawn into it.
  const ready = useSyncExternalStore(everyHalfSecond, () => !offline && source() !== null, () => false);

  useEffect(() => {
    if (mode !== "webkit") return;
    pip.keepReady(ready);
  }, [mode, pip, ready]);

  useEffect(() => {
    if (!offline || !active) return;
    const timer = setTimeout(() => pip.close(), OFFLINE_CLOSE_MS);
    return () => clearTimeout(timer);
  }, [active, offline, pip]);

  /** Call it from the tap itself. Resolves to null, or to what to tell the person. */
  const toggle = useCallback((): Promise<string | null> => {
    if (pip.isActive()) {
      pip.close();
      return Promise.resolve(null);
    }
    return mode === "unsupported" ? Promise.resolve(reason || NO_PICTURE) : pip.open();
  }, [mode, pip, reason]);

  /** In the Home Screen app of an iPhone or iPad, which iOS gives no window. Asked each time, for the day it does. */
  const needsSafari = useCallback(() => ios && readStandalone() && !pip.isActive() && !pip.allowed(), [ios, pip]);

  return { active, ready, needsSafari, supported: mode !== "unsupported", mode, ios, toggle };
}

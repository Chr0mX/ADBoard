"use client";

import type { Severity } from "@/lib/events/client";

/*
 * A short sound when a new warning or error comes in while a page is open. Off until it is turned on, for this browser
 * only; `/` and `/m/` each remember their own choice.
 */

const DESKTOP_KEY = "adboard-alert-sound";
const MOBILE_KEY = "adboard-m-alert-sound";

export function alertSoundKey(): string {
  return typeof location !== "undefined" && location.pathname.startsWith("/m") ? MOBILE_KEY : DESKTOP_KEY;
}

export function alertSoundOn(): boolean {
  try {
    return localStorage.getItem(alertSoundKey()) === "1";
  } catch {
    return false;
  }
}

let audio: AudioContext | null = null;

/** Two notes: rising for a warning, falling for an error. Silent until the person has clicked somewhere on the page. */
export function playAlertSound(severity: Severity) {
  try {
    audio ??= new AudioContext();
    const context = audio;
    if (context.state === "suspended") void context.resume();
    const serious = severity === "error" || severity === "critical";
    (serious ? [660, 440] : [520, 660]).forEach((frequency, index) => {
      const start = context.currentTime + index * 0.16;
      const tone = context.createOscillator();
      const volume = context.createGain();
      tone.frequency.value = frequency;
      volume.gain.setValueAtTime(0.0001, start);
      volume.gain.exponentialRampToValueAtTime(0.12, start + 0.02);
      volume.gain.exponentialRampToValueAtTime(0.0001, start + 0.15);
      tone.connect(volume).connect(context.destination);
      tone.start(start);
      tone.stop(start + 0.16);
    });
  } catch {
    // No sound output.
  }
}

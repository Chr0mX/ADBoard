/*
 * The settings of the live video (what scrcpy encodes on the phone and sends here), in words and numbers: the presets, the
 * limits of Custom, and how the video's size compares with the phone's own display. None of this changes the phone's
 * display; that is `lib/devices/display-size.ts`.
 *
 * Pure module (tests load it through `lib/testing/tsx-loader.mjs`).
 */
import { sizeText } from "@/lib/devices/display-size";

export const SCRCPY_QUALITIES = ["low", "balanced", "high", "original", "custom"] as const;
export type StreamPresetId = (typeof SCRCPY_QUALITIES)[number];

export interface StreamPreset {
  id: Exclude<StreamPresetId, "custom">;
  label: string;
  /** Long edge of the video in pixels; 0 keeps the phone's current display size. */
  maxSize: number;
  mbps: string;
  fps: string;
}

/** What each preset sends to scrcpy-server (agent `video_launch_for`). Balanced leaves two values to scrcpy. */
export const STREAM_PRESETS: readonly StreamPreset[] = [
  { id: "low", label: "Low", maxSize: 720, mbps: "1 Mbps", fps: "15 FPS" },
  { id: "balanced", label: "Balanced", maxSize: 1280, mbps: "8 Mbps (scrcpy's default)", fps: "no FPS limit" },
  { id: "high", label: "High", maxSize: 1920, mbps: "8 Mbps", fps: "60 FPS" },
  { id: "original", label: "Original", maxSize: 0, mbps: "16 Mbps", fps: "60 FPS" },
];

/** "max 1280 px", or for 0 what it really does. */
export function edgeText(maxSize: number): string {
  return maxSize === 0 ? "phone's current size" : `max ${maxSize} px`;
}

export function presetText(preset: StreamPreset): string {
  return `${edgeText(preset.maxSize)}, ${preset.mbps}, ${preset.fps}`;
}

/** Custom defaults and limits (the agent keeps to the same range). */
export const CUSTOM_DEFAULTS = { maxSize: 1280, videoBitRate: 4_000_000, maxFps: 30 };
export const CUSTOM_LIMITS = {
  /** Between 1 and 119 the agent would use 120. */
  maxSize: { min: 0, smallest: 120, max: 4096 },
  bitRateMbps: { min: 0.25, max: 40 },
  maxFps: { min: 5, max: 120 },
};

export interface StreamValues {
  maxSize: number;
  videoBitRate: number;
  maxFps: number;
}

/** The three fields as typed. */
export interface StreamDraft {
  size: string;
  mbps: string;
  fps: string;
}

export function draftOf(values: StreamValues): StreamDraft {
  return { size: String(values.maxSize), mbps: String(values.videoBitRate / 1_000_000), fps: String(values.maxFps) };
}

/** What is wrong with each field, and the values when nothing is. */
export function checkDraft(draft: StreamDraft): { values: StreamValues | null; errors: Partial<Record<keyof StreamDraft, string>> } {
  const { maxSize, bitRateMbps, maxFps } = CUSTOM_LIMITS;
  const number = (text: string) => (text.trim() === "" ? NaN : Number(text));
  const size = number(draft.size);
  const mbps = number(draft.mbps);
  const fps = number(draft.fps);
  const errors: Partial<Record<keyof StreamDraft, string>> = {};
  if (!Number.isInteger(size) || (size !== maxSize.min && (size < maxSize.smallest || size > maxSize.max)))
    errors.size = `Use 0, or a whole number from ${maxSize.smallest} to ${maxSize.max}.`;
  if (!(mbps >= bitRateMbps.min && mbps <= bitRateMbps.max)) errors.mbps = `Use ${bitRateMbps.min} to ${bitRateMbps.max} Mbps.`;
  if (!Number.isInteger(fps) || fps < maxFps.min || fps > maxFps.max) errors.fps = `Use a whole number from ${maxFps.min} to ${maxFps.max}.`;
  if (Object.keys(errors).length > 0) return { values: null, errors };
  return { values: { maxSize: size, videoBitRate: Math.round(mbps * 1_000_000), maxFps: fps }, errors };
}

export function sameValues(a: StreamValues, b: StreamValues): boolean {
  return a.maxSize === b.maxSize && a.videoBitRate === b.videoBitRate && a.maxFps === b.maxFps;
}

export interface SizedPhone {
  name: string;
  resolution: { width: number; height: number };
}

const named = (phones: readonly SizedPhone[], all: number) => (all > 1 ? ` (${phones.map((phone) => phone.name).join(", ")})` : "");

/** How the video's size compares with the display of the phones it comes from, a line for each case that applies. */
export function compareWithPhones(maxSize: number, phones: readonly SizedPhone[]): string[] {
  const known = phones.filter(({ resolution }) => resolution.width > 0 && resolution.height > 0);
  if (known.length === 0) return [];
  const edge = ({ resolution }: SizedPhone) => Math.max(resolution.width, resolution.height);
  if (maxSize === 0) {
    const sizes = known.map(({ name, resolution }) => `${known.length > 1 ? `${name} ` : ""}${sizeText(resolution.width, resolution.height)}`);
    return [`The stream matches the phone's current display size: ${sizes.join(", ")}.`];
  }
  const smaller = known.filter((phone) => edge(phone) > maxSize);
  const larger = known.filter((phone) => edge(phone) < maxSize);
  const lines: string[] = [];
  if (smaller.length > 0) lines.push(`Stream is downscaled for smoother viewing${named(smaller, known.length)}. Apps still run at the phone's full resolution.`);
  if (larger.length > 0) lines.push(`Higher than the phone's current display size${named(larger, known.length)}: won't add extra detail.`);
  return lines;
}

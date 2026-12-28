/**
 * What a screenshot step's file would be called, for the preview in the studio. The agent names the real file
 * (`crates/adboard-agent/src/flow/shots.rs`); this follows its rules closely enough to show the result.
 *
 * Pure module: no React, no browser APIs, so it runs under `node --test`.
 */
import type { FlowAction, FlowScreenshot } from "./flow-types.ts";

export type ScreenshotAction = Extract<FlowAction, { type: "screenshot" }>;

/** What every screenshot step can fill in, besides saved values. */
export const SHOT_WORDS = ["model", "device", "macro", "step", "date", "ts"] as const;
export const DEFAULT_TAG = "{macro}_{step}_{ts}";
export const MAX_TAG = 120;
export const MAX_SUBFOLDER = 120;
export const MAX_CAPTION = 300;
const MAX_FOLDERS = 3;

export const newScreenshot = (): ScreenshotAction => ({
  type: "screenshot",
  tag: DEFAULT_TAG,
  subfolder: "",
  reuseFrame: true,
  sendToDiscord: false,
  discordCaption: "",
  discordCooldownSecs: 0,
  ignoreQuietHours: false,
});

const RESERVED = /^(CON|PRN|AUX|NUL|CONIN\$|CONOUT\$|(COM|LPT)[0-9¹²³])$/i;
const encoder = new TextEncoder();

/** `text` as part of a file name: no separators, nothing Windows refuses, no `..`, no dots or spaces at its ends. */
export function cleanPart(text: string, maxBytes = 60): string {
  let safe = text
    .replace(/[\u200b-\u200f\u202a-\u202e\u2060-\u2069\ufeff]/g, "")
    .replace(/[\u0000-\u001f\u007f-\u009f/\\:*?"<>|]/g, "_")
    .split(/\s+/)
    .filter(Boolean)
    .join(" ");
  while (safe.includes("..")) safe = safe.replaceAll("..", "_");
  let out = "";
  let bytes = 0;
  for (const char of safe) {
    bytes += encoder.encode(char).length;
    if (bytes > maxBytes) break;
    out += char;
  }
  return out.replace(/^[ .]+|[ .]+$/g, "");
}

function segment(text: string, maxBytes: number): string {
  const name = cleanPart(text, maxBytes);
  return RESERVED.test(name.split(".")[0].trimEnd()) ? `_${name}` : name;
}

/** Fill in `{name}` once: a value is not read again for more names. */
function fill(text: string, words: Record<string, string>): string {
  return text.replace(/\{([A-Za-z_]\w{0,31})\}/g, (whole, name: string) => (Object.hasOwn(words, name) ? words[name] : whole));
}

/** Why these folders are refused, or null. */
export function subfolderProblem(subfolder: string): string | null {
  if (!subfolder.trim()) return null;
  const parts = subfolder.split("/").map((p) => p.trim());
  if (/[\\:]/.test(subfolder) || parts.some((p) => !p || p.includes("..") || /^\.+$/.test(p))) return "Folders only, such as {macro}/{date}: no drive, no .., no slash at either end.";
  return parts.length > MAX_FOLDERS ? `At most ${MAX_FOLDERS} folders deep.` : null;
}

const two = (n: number) => String(n).padStart(2, "0");

/** Date and time as the agent writes them. */
export function timeWords(at: Date): { date: string; ts: string } {
  const [y, m, d] = [at.getFullYear(), two(at.getMonth() + 1), two(at.getDate())];
  return { date: `${y}-${m}-${d}`, ts: `${y}${m}${d}-${two(at.getHours())}${two(at.getMinutes())}${two(at.getSeconds())}` };
}

/** The path inside Files, with these values. */
export function previewPath(action: Pick<ScreenshotAction, "tag" | "subfolder">, serial: string, words: Record<string, string>): string {
  const safe = Object.fromEntries(Object.entries(words).map(([name, value]) => [name, cleanPart(value)]));
  const folders = subfolderProblem(action.subfolder)
    ? []
    : action.subfolder
        .split("/")
        .map((part) => segment(fill(part, safe), 64))
        .filter(Boolean);
  const wanted = segment(fill(action.tag.trim() || DEFAULT_TAG, safe), 120);
  const stem = /[^_ ]/.test(wanted) ? wanted : safe.ts || "screenshot";
  return ["Screenshots", serial, ...folders, `${stem}.png`].join("/");
}

/** `text` with `{name}` put in at the cursor, and where the cursor goes. */
export function insertWord(text: string, name: string, from: number, to: number, max: number): { text: string; at: number } | null {
  const word = `{${name}}`;
  const next = text.slice(0, from) + word + text.slice(to);
  return next.length > max ? null : { text: next, at: from + word.length };
}

const DISCORD_LABEL: Record<string, string> = {
  queued: "Discord: sending",
  sent: "Sent to Discord",
  failed: "Discord failed",
  skipped: "Not sent to Discord",
  quiet_hours: "Held by quiet hours",
  rate_limited: "Held by the Discord limit",
  remote_agent_unsupported: "Discord is not set up on that computer",
  would_send: "Would be sent to Discord",
};

export type ShotTone = "good" | "bad" | "plain";

/** What to say about a picture's way to Discord; null when its step sends nothing there. */
export function discordLabel(shot: Pick<FlowScreenshot, "discordStatus" | "discordReason">): { text: string; tone: ShotTone; why?: string } | null {
  const status = shot.discordStatus;
  if (!status) return null;
  const tone: ShotTone = status === "sent" ? "good" : status === "failed" ? "bad" : "plain";
  return { text: DISCORD_LABEL[status] ?? `Discord: ${status}`, tone, ...(shot.discordReason ? { why: shot.discordReason } : {}) };
}

/** The picture a `macro.screenshot` event is about; without a path when it is on another computer or was not saved. */
export function shotOfEvent(event: { kind: string; host?: string; meta?: Record<string, unknown> }): Pick<FlowScreenshot, "discordStatus" | "discordReason"> & { path?: string } | null {
  if (event.kind !== "macro.screenshot") return null;
  const text = (key: string) => (typeof event.meta?.[key] === "string" ? (event.meta[key] as string) : undefined);
  return { path: event.host ? undefined : text("path"), discordStatus: text("discordStatus"), discordReason: text("discordReason") };
}

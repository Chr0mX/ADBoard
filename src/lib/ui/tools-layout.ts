/**
 * The phone's Tools chrome has two layouts: a rail on the right edge and a
 * panel along the bottom. This file holds what both share and what can be
 * checked without a browser.
 */
import type { TaskbarGroup, TaskbarToolId } from "./taskbar-pins";

export type ToolsLayout = "rail" | "console";

/** localStorage: which layout this browser uses. */
export const TOOLS_LAYOUT_KEY = "adboard-tools-layout";
/** sessionStorage: "1" shown, "0" folded to the side key. */
export const TOOLS_OPEN_KEY = "adboard-tools-open";

/** Dispatch on window when page chrome the tools avoid changes size. */
export const FLOAT_RECLAMP_EVENT = "pc-float-reclamp";

export function parseToolsLayout(raw: string | null | undefined): ToolsLayout {
  return raw === "rail" ? "rail" : "console";
}

/** First visit of a session. The bottom panel covers the taskbar, so it starts folded; so does the rail on a short screen. */
export function toolsOpenByDefault(layout: ToolsLayout, viewportHeight: number): boolean {
  return layout === "rail" && viewportHeight >= 520;
}

/** Every pinnable tool, grouped as the bottom bar groups them, in the order both layouts show them. */
export const TOOL_GROUP_ORDER: Record<TaskbarGroup, readonly TaskbarToolId[]> = {
  view: ["keyboard", "mouse", "rotate", "fullscreen", "pip", "grid", "refresh", "quiet", "macro", "desk"],
  capture: ["record", "replay", "apk"],
  device: ["stats", "devices", "cursor", "restart", "info", "quick"],
};

/** Quiet is a switch, so the bottom panel lists it with the stream switches instead of the keys. */
export const PANEL_SWITCH_TOOL: TaskbarToolId = "quiet";

export function panelKeys(): TaskbarToolId[] {
  return [...TOOL_GROUP_ORDER.view, ...TOOL_GROUP_ORDER.capture, ...TOOL_GROUP_ORDER.device].filter(
    (id) => id !== PANEL_SWITCH_TOOL,
  );
}

/** Text under a key. Full names stay in the accessible labels. */
export const TOOL_CAPTIONS: Record<TaskbarToolId, string> = {
  keyboard: "Keys",
  mouse: "Touch",
  record: "Record",
  replay: "Replay",
  refresh: "Refresh",
  apk: "Install",
  grid: "Grid",
  stats: "Stats",
  devices: "Devices",
  desk: "Manage",
  cursor: "Cursor",
  restart: "Restart",
  info: "Info",
  quick: "Actions",
  rotate: "Rotate",
  fullscreen: "Full",
  pip: "Pop out",
  quiet: "Quiet",
  macro: "Macros",
};

export interface BandInput {
  /** Where the box would like to start. */
  preferredTop: number;
  /** Its natural height. */
  height: number;
  /** Highest and lowest usable y. */
  top: number;
  bottom: number;
  /** Vertical ranges to stay off, gaps included. */
  blocked?: ReadonlyArray<readonly [number, number]>;
  /** Smallest shortened height worth showing. */
  minHeight?: number;
}

/**
 * Where a box of `height` goes between `top` and `bottom` without covering
 * the blocked ranges: as near `preferredTop` as it fits. When no free band is
 * tall enough it takes the tallest one and returns a `maxHeight` to scroll in.
 */
export function fitBand({ preferredTop, height, top, bottom, blocked = [], minHeight = 140 }: BandInput): {
  top: number;
  maxHeight: number | null;
} {
  const bands: Array<[number, number]> = [];
  let cursor = top;
  for (const [from, to] of [...blocked].sort((a, b) => a[0] - b[0])) {
    if (from > cursor) bands.push([cursor, Math.min(from, bottom)]);
    cursor = Math.max(cursor, to);
  }
  if (cursor < bottom) bands.push([cursor, bottom]);
  const usable = bands.filter(([from, to]) => to > from);

  const place = ([from, to]: [number, number]) => Math.min(Math.max(preferredTop, from), to - height);
  const fitting = usable.filter(([from, to]) => to - from >= height);
  if (fitting.length > 0) {
    const best = fitting.reduce((a, b) => (Math.abs(place(b) - preferredTop) < Math.abs(place(a) - preferredTop) ? b : a));
    return { top: place(best), maxHeight: null };
  }
  const tallest = usable.reduce<[number, number] | null>((a, b) => (a && a[1] - a[0] >= b[1] - b[0] ? a : b), null);
  if (tallest && tallest[1] - tallest[0] >= minHeight) {
    return { top: tallest[0], maxHeight: Math.floor(tallest[1] - tallest[0]) };
  }
  // Nowhere to hide: use the whole height rather than show nothing.
  return { top, maxHeight: Math.max(0, Math.floor(bottom - top)) };
}

/* ------------------------------ where the person put them ------------------------------ */

/** localStorage: where the rail and the side key were moved to, for each screen width. */
export const TOOLS_PLACE_KEY = "adboard-tools-place";

export type ToolsPart = "rail" | "key";
/** For each part: a screen width, and how far down its room the part sits there (0 the top, 1 the bottom). */
export type ToolsPlaces = Record<ToolsPart, Record<string, number>>;

/** Widths kept per part, the newest ones. A phone has two; a window that is resized would collect them for ever. */
const PLACES_KEPT = 8;

/**
 * The name of a viewport. Only its width: the height changes whenever the keyboard or the browser's own bars come and go,
 * and turning the phone changes the width too.
 */
const placeName = (width: number) => `w${Math.round(width)}`;

export function parsePlaces(raw: string | null | undefined): ToolsPlaces {
  const places: ToolsPlaces = { rail: {}, key: {} };
  try {
    const saved = JSON.parse(raw ?? "") as Partial<Record<ToolsPart, Record<string, unknown>>> | null;
    for (const part of ["rail", "key"] as const) {
      for (const [name, share] of Object.entries(saved?.[part] ?? {}).slice(-PLACES_KEPT)) {
        if (/^w\d{1,5}$/.test(name) && typeof share === "number" && Number.isFinite(share)) places[part][name] = Math.min(1, Math.max(0, share));
      }
    }
  } catch {
    // Damaged: as if nothing had been moved.
  }
  return places;
}

export function placeFor(places: ToolsPlaces, part: ToolsPart, width: number): number | null {
  return places[part][placeName(width)] ?? null;
}

/** What to save after moving `part` on a screen this wide. */
export function withPlace(places: ToolsPlaces, part: ToolsPart, width: number, share: number): string {
  const name = placeName(width);
  const others = Object.entries(places[part]).filter(([key]) => key !== name);
  const kept = [...others.slice(-(PLACES_KEPT - 1)), [name, Math.round(Math.min(1, Math.max(0, share)) * 1000) / 1000] as const];
  return JSON.stringify({ ...places, [part]: Object.fromEntries(kept) });
}

type Room = { top: number; bottom: number };

/** A place inside the room for a box of this height, whatever was asked for. */
export function clampTop(top: number, room: Room, height: number): number {
  return Math.round(Math.max(room.top, Math.min(top, room.bottom - height)));
}

export function topFromShare(share: number, room: Room, height: number): number {
  return clampTop(room.top + share * Math.max(0, room.bottom - room.top - height), room, height);
}

export function shareFromTop(top: number, room: Room, height: number): number {
  const travel = room.bottom - room.top - height;
  return travel <= 0 ? 0 : (clampTop(top, room, height) - room.top) / travel;
}

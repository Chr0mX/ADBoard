// What the leader's screen looked like where it was touched, and what the finger did. Pure.

import type { GestureStroke, NormalizedPoint } from "../devices/types.ts";

/** A part of a picture, as 0–1 of the whole. */
export interface Area {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** What to cut out of the leader's picture, where a follower should show it, and where the touch was inside it. */
export interface Cut {
  crop: Area;
  roi: Area;
  anchor?: NormalizedPoint;
}

/** The sides of the square around a touch, as a part of the screen's short side: a small one, then a wider one. */
const TOUCH_SIDES = [0.18, 0.36];
/** A follower may show the same thing this far away (of the whole screen), on each side. */
const SEARCH_MARGIN = 0.08;
/** Points kept for one finger (the agent takes up to 256). */
const MAX_POINTS = 120;

const clamp = (value: number, low: number, high: number) => Math.min(high, Math.max(low, value));

function widened(area: Area, by: number): Area {
  const x = clamp(area.x - by, 0, 1);
  const y = clamp(area.y - by, 0, 1);
  return { x, y, width: clamp(area.x + area.width + by, 0, 1) - x, height: clamp(area.y + area.height + by, 0, 1) - y };
}

/** The screen without its outermost edge, looked for anywhere: for input that has no place (a key, Back). */
export function screenCut(): Cut {
  return { crop: { x: 0.05, y: 0.05, width: 0.9, height: 0.9 }, roi: { x: 0, y: 0, width: 1, height: 1 } };
}

/**
 * The pictures for a touch at `point`, best first: around the finger, wider around it (when the near one is one flat
 * colour), and the whole screen (when that is flat too).
 */
export function touchCuts(point: NormalizedPoint, width: number, height: number): Cut[] {
  const short = Math.min(width, height);
  if (short <= 0) return [];
  const around = TOUCH_SIDES.map((side) => {
    const w = (short * side) / width;
    const h = (short * side) / height;
    // At an edge the square moves inwards, so the finger is not in its middle there.
    const crop = { x: clamp(point.x - w / 2, 0, 1 - w), y: clamp(point.y - h / 2, 0, 1 - h), width: w, height: h };
    return {
      crop,
      roi: widened(crop, SEARCH_MARGIN),
      anchor: { x: clamp((point.x - crop.x) / w, 0, 1), y: clamp((point.y - crop.y) / h, 0, 1) },
    };
  });
  return [...around, screenCut()];
}

export interface Sample {
  /** Milliseconds on any steady clock. */
  at: number;
  point: NormalizedPoint;
}

/** One finger from down to up, as the agent plays it. */
export function strokeOf(samples: Sample[]): GestureStroke | null {
  if (samples.length === 0) return null;
  const first = samples[0];
  const last = samples[samples.length - 1];
  // A long drag keeps every n-th point, and always where it ended.
  const every = Math.ceil(samples.length / MAX_POINTS);
  const kept = samples.filter((_, i) => i % every === 0);
  if (kept[kept.length - 1] !== last) kept.push(last);
  const still = kept.every((s) => s.point.x === first.point.x && s.point.y === first.point.y);
  return {
    pointer: 0,
    startMs: 0,
    durationMs: clamp(Math.round(last.at - first.at), 30, 60_000),
    points: (still ? [first] : kept).map((s) => ({ x: clamp(s.point.x, 0, 1), y: clamp(s.point.y, 0, 1) })),
  };
}

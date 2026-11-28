/**
 * A bounded queue of media segments waiting for the SourceBuffer.
 *
 * The MSE path (pages opened by LAN IP, without WebCodecs) appended every
 * segment to an array and waited for the SourceBuffer. When appends are slower
 * than the stream (a busy iPhone), that array grew without limit. Past `limit`
 * waiting segments the queue is emptied and everything is refused until the
 * next keyframe, the same rule as the WebCodecs decode gate: a gap in delta
 * frames cannot be decoded anyway.
 *
 * Pure module: runs under `node --test`.
 */
export const MAX_MSE_QUEUE = 90;

export interface BoundedSegmentQueue<T> {
  /** Add a segment; false when it was refused (dropping until a keyframe). */
  push(segment: T, isKey: boolean): boolean;
  /** Add a segment that must never be dropped (the init segment). */
  pushRequired(segment: T): void;
  shift(): T | undefined;
  unshift(segment: T): void;
  clear(): void;
  readonly length: number;
  /** Segments refused or thrown away so far. */
  readonly dropped: number;
}

export function createSegmentQueue<T>(limit = MAX_MSE_QUEUE): BoundedSegmentQueue<T> {
  let items: T[] = [];
  let dropping = false;
  let dropped = 0;
  return {
    push(segment, isKey) {
      if (dropping) {
        if (!isKey) {
          dropped += 1;
          return false;
        }
        dropping = false;
      }
      if (items.length >= limit) {
        dropped += items.length + 1;
        items = [];
        dropping = true;
        return false;
      }
      items.push(segment);
      return true;
    },
    pushRequired(segment) {
      items.push(segment);
    },
    shift: () => items.shift(),
    unshift(segment) {
      items.unshift(segment);
    },
    clear() {
      items = [];
      dropping = false;
    },
    get length() {
      return items.length;
    },
    get dropped() {
      return dropped;
    },
  };
}

/** Keep at most this many seconds of already played video in the SourceBuffer. */
export const MSE_KEEP_BEHIND_SECONDS = 4;

/**
 * The range of played media to remove, or null when there is nothing safe to remove.
 *
 * Removing frames from an MSE buffer also removes every later frame that depends on them, up to the next
 * keyframe. Cutting at an arbitrary time inside a GOP removes the GOP's keyframe and with it the whole GOP,
 * the picture on screen included, until the next keyframe arrives (seconds with a phone's long GOP). So the
 * cut is made only at a keyframe: the newest one that is at least `MSE_KEEP_BEHIND_SECONDS` behind both the
 * playhead and the newest buffered picture (a stranded playhead must not empty the buffer either).
 * `keyTimes` are the buffered keyframe times, in the same timeline as the buffer.
 */
export function trimRange(
  bufferedStart: number,
  currentTime: number,
  bufferedEnd: number,
  keyTimes: readonly number[],
): { start: number; end: number } | null {
  const limit = Math.min(currentTime, bufferedEnd) - MSE_KEEP_BEHIND_SECONDS;
  let cut = -1;
  for (const time of keyTimes) if (time > bufferedStart && time <= limit && time > cut) cut = time;
  // Stop just short of the keyframe so rounding can never take the keyframe itself.
  return cut >= 0 && cut - bufferedStart >= 2 ? { start: bufferedStart, end: cut - 0.002 } : null;
}

/** The smallest range that frees space when the buffer is full: up to the first keyframe behind the playhead. */
export function quotaRange(
  bufferedStart: number,
  currentTime: number,
  keyTimes: readonly number[],
): { start: number; end: number } | null {
  let cut = Number.POSITIVE_INFINITY;
  for (const time of keyTimes) if (time > bufferedStart + 0.05 && time < currentTime && time < cut) cut = time;
  return Number.isFinite(cut) ? { start: bufferedStart, end: cut - 0.002 } : null;
}

/** Nothing buffered for this long, with pictures appended and the page visible, counts as a stuck player. */
export const MSE_EMPTY_STUCK_MS = 1200;

/** The playhead may sit this far past the newest buffered picture before it counts as stranded (normal starvation is a few frames). */
export const MSE_STRANDED_SECONDS = 0.5;

/**
 * Where to seek when the playhead is not on the buffered video: past its end (a hidden tab let the clock run on
 * while pictures were appended behind it, so the element shows its last frame for ever), or before its start.
 * Returns just behind the newest buffered picture (MSE decodes forward from the keyframe that the trim keeps),
 * or null when the playhead is where it should be.
 */
export function strandedSeekTarget(bufferedStart: number, bufferedEnd: number, currentTime: number): number | null {
  if (!(bufferedEnd > bufferedStart)) return null;
  if (currentTime >= bufferedStart - 0.05 && currentTime <= bufferedEnd + MSE_STRANDED_SECONDS) return null;
  return Math.max(bufferedStart, bufferedEnd - 0.1);
}

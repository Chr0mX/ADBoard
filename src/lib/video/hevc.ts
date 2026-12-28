/*
 * An iPhone on iOS 27 encodes its screen as HEVC. A browser that can decode it gets the phone's own pictures; for the
 * others the agent converts them to H.264, which costs its processor an encode per phone.
 *
 * The page says what it can do when it opens the video socket. It also takes it back: whenever HEVC brings no picture
 * here, whatever the reason, the phone's stream is opened again without it.
 *
 * Pure module: runs under `node --test`.
 */

/** localStorage: "off" never asks for HEVC. Anything else lets the page find out. */
export const HEVC_KEY = "adboard-video-hevc";

/** About the largest iPhone screen: Main profile, level 5.1. */
export const HEVC_PROBE = { codec: "hev1.1.6.L153.B0", codedWidth: 1290, codedHeight: 2796 } as const;

/** Behind the address of the video socket. An agent that does not know it sends H.264. */
export const HEVC_QUERY = "?codecs=hevc";

export interface HevcUnit {
  /** Decodable on its own (IDR, CRA or BLA). */
  key: boolean;
  /** It holds a picture, not only parameter sets. */
  picture: boolean;
}

/** What one access unit is, from the first byte of each NAL unit. */
export function hevcUnit(headers: Iterable<number>): HevcUnit {
  let key = false;
  let picture = false;
  for (const header of headers) {
    const type = (header >> 1) & 0x3f;
    if (type >= 32) continue;
    picture = true;
    if (type >= 16 && type <= 21) key = true;
  }
  return { key, picture };
}

/** Said by the page on the video socket: its decoder starts over. The agent answers with the pictures since the last keyframe, or a new one. */
export const RESYNC_MESSAGE = JSON.stringify({ type: "viewer", resync: true });

/** A decoder has this long to get through the pictures that lead up to the current one. */
export const CATCH_UP_MS = 4000;

/**
 * Is the decoder still working off the pictures it was given to catch up? They all arrive at once, so its queue is long
 * and new pictures wait behind them: that is no backlog, and dropping a picture then would start it all over.
 */
export function catchingUp({ left, queue, drained, sinceMs }: { left: number; queue: number; drained: number; sinceMs: number }): boolean {
  return left > 0 || (queue >= drained && sinceMs < CATCH_UP_MS);
}

/** A decoder that got pictures and showed none for this long will not. */
export const NO_PICTURE_MS = 4000;
/** Nor is the phone going to send a keyframe after this. The agent asked for one, and offers what it has kept. */
export const NO_KEYFRAME_MS = 7000;

export interface HevcProgress {
  now: number;
  /** When the first picture arrived on this socket, or null. */
  firstUnitAt: number | null;
  /** Since when the agent holds pictures back because there was no keyframe, or null. */
  heldBackSince: number | null;
  /** Pictures decoded on this socket. */
  decoded: number;
}

/** Is it time to do without HEVC? Never once it has shown a picture: what goes wrong later is counted as trouble. */
export function hevcFails({ now, firstUnitAt, heldBackSince, decoded }: HevcProgress): boolean {
  if (decoded > 0) return false;
  if (firstUnitAt !== null) return now - firstUnitAt >= NO_PICTURE_MS;
  return heldBackSince !== null && now - heldBackSince >= NO_KEYFRAME_MS;
}

/** Decoder errors, backlogs and stalls: this many within `TROUBLE_MS` and the phone's stream is converted instead. */
export const TROUBLE_LIMIT = 3;
export const TROUBLE_MS = 20_000;

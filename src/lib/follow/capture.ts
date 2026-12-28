// The leader's picture as it is on this page, cut down to what a follower is compared with. Browser only.

import { videoCanvas } from "@/lib/video/hub";
import type { Cut } from "./geometry";

/** One picture, as `POST /api/follow/{id}/steps` takes it. */
export interface Reference {
  image: string;
  screenWidth: number;
  screenHeight: number;
  roi: Cut["roi"];
  anchor?: Cut["anchor"];
}

/** The longest side of a picture around a touch, and of the whole screen. */
const PART_SIDE = 200;
const SCREEN_SIDE = 160;
/** The agent keeps pictures of up to 48 KB; base64 is a third longer. */
const MAX_BASE64 = 60_000;

function encode(source: HTMLCanvasElement, cut: Cut): Reference | null {
  const width = Math.round(cut.crop.width * source.width);
  const height = Math.round(cut.crop.height * source.height);
  if (width < 12 || height < 12) return null;
  const canvas = document.createElement("canvas");
  let scale = Math.min(1, (cut.anchor ? PART_SIDE : SCREEN_SIDE) / Math.max(width, height));
  for (let attempt = 0; attempt < 4; attempt += 1) {
    canvas.width = Math.max(12, Math.round(width * scale));
    canvas.height = Math.max(12, Math.round(height * scale));
    const context = canvas.getContext("2d");
    if (!context) return null;
    context.imageSmoothingQuality = "high";
    context.drawImage(source, cut.crop.x * source.width, cut.crop.y * source.height, width, height, 0, 0, canvas.width, canvas.height);
    const image = canvas.toDataURL("image/png").split(",")[1] ?? "";
    if (image.length === 0) return null;
    if (image.length <= MAX_BASE64) {
      // The screen's size at the same scale as the picture, so the agent looks for it at the right size.
      const applied = canvas.width / width;
      return {
        image,
        screenWidth: Math.max(1, Math.round(source.width * applied)),
        screenHeight: Math.max(1, Math.round(source.height * applied)),
        roi: cut.roi,
        anchor: cut.anchor,
      };
    }
    scale *= 0.7;
  }
  return null;
}

/** The pictures of `serial` now, one per cut. Empty when this page shows no picture of the phone. */
export function capture(serial: string, cuts: (width: number, height: number) => Cut[]): Reference[] {
  const source = videoCanvas(serial);
  if (!source || source.width === 0 || source.height === 0) return [];
  try {
    return cuts(source.width, source.height).flatMap((cut) => encode(source, cut) ?? []);
  } catch {
    // A canvas the browser will not read back: the step goes without a picture.
    return [];
  }
}

/*
 * The other controlled phones, small, in the empty space on both sides of the big picture. Pure: how many fit, how large,
 * and on which side.
 */
import { fixedPack } from "@/lib/ui/grid-layout";

/** Wider than this is no longer a small window; narrower shows nothing of use. */
export const SIDE_MAX_W = 200;
export const SIDE_MIN_W = 84;
const GAP = 8;
/** What a tile adds around its picture: padding and border, and the name below. */
export const TILE_FRAME_W = 14;
export const TILE_FRAME_H = 38;

export interface SideLayout {
  left: number;
  right: number;
  /** Width of one tile, its frame included. */
  tileW: number;
  cols: number;
  /** Phones there is no room for. */
  more: number;
}

/** The largest tile that lets `count` of them stand in one side. */
function pack(count: number, width: number, height: number, aspect: number): { tileW: number; cols: number } {
  let best = { tileW: 0, cols: 1 };
  for (let cols = 1; cols <= count; cols += 1) {
    const rows = Math.ceil(count / cols);
    const inner = fixedPack(cols, rows, width - cols * TILE_FRAME_W, height, aspect, GAP, TILE_FRAME_H).tileW;
    const tileW = inner > 0 ? Math.min(SIDE_MAX_W, inner + TILE_FRAME_W) : 0;
    if (tileW > best.tileW) best = { tileW, cols };
  }
  return best;
}

/** `aspect`: width by height of the tallest picture. Null when there is nothing to show or no room for even one. */
export function sideLayout(total: number, width: number, height: number, aspect: number): SideLayout | null {
  for (let shown = total; shown > 0; shown -= 1) {
    const left = Math.ceil(shown / 2);
    const { tileW, cols } = pack(left, width, height, aspect);
    if (tileW >= SIDE_MIN_W) return { left, right: shown - left, tileW, cols, more: total - shown };
  }
  return null;
}

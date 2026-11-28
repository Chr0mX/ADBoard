/**
 * The placeholder behind a phone's picture before its video arrives: the phone's own hue (`wallpaperHue`),
 * as one tone shift from a muted shade to near black. One hue only, so each phone keeps its identity colour
 * without a rainbow; the live picture is what carries colour on the page.
 *
 * Pure module: runs under `node --test`.
 */
export function phoneWallpaper(hue: number): string {
  const h = ((Math.round(hue) % 360) + 360) % 360;
  return `linear-gradient(165deg, hsl(${h} 32% 20%), hsl(${h} 26% 9%))`;
}

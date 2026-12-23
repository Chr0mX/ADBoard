/** Pure parts of the text size setting (unit tested). */
export const TEXT_SIZE_KEY = "adboard-m-text-size";
export type TextSize = "compact" | "standard";

export function parseTextSize(value: string | null): TextSize {
  return value === "standard" ? "standard" : "compact";
}

/** iPhone, iPad and iPod (an iPad that reports itself as a Mac included). */
export function isIosDevice(nav: { userAgent?: string; platform?: string; maxTouchPoints?: number } | undefined): boolean {
  if (!nav) return false;
  if (/iPhone|iPad|iPod/.test(nav.userAgent ?? "")) return true;
  return nav.platform === "MacIntel" && (nav.maxTouchPoints ?? 0) > 1;
}

/**
 * Viewport meta for a size. Compact fields are small, so on iOS it sets maximum-scale=1, which stops the focus zoom
 * and which Safari ignores for pinch-zoom. Android Chrome obeys it and would lock pinch-zoom (WCAG 1.4.4), and has no
 * focus zoom to stop, so there Compact leaves zoom on like Standard.
 */
export function viewportFor(size: TextSize, current: string, ios = true): string {
  const max = size === "standard" || !ios ? "5" : "1";
  return /maximum-scale=[^,]*/.test(current)
    ? current.replace(/maximum-scale=[^,]*/, `maximum-scale=${max}`)
    : `${current}, maximum-scale=${max}`;
}

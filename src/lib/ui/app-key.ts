/**
 * The name a setting is stored under. The phone app (`/m/`) and the page at `/` share one origin, so the phone app's own
 * layout goes under `adboard-m-…` and the two never move each other.
 */
export function appKeyFor(pathname: string, key: `adboard-${string}`): string {
  return pathname === "/m" || pathname.startsWith("/m/") ? key.replace(/^adboard-/, "adboard-m-") : key;
}

export function appKey(key: `adboard-${string}`): string {
  return typeof location === "undefined" ? key : appKeyFor(location.pathname, key);
}

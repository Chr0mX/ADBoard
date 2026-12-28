/*
 * How close together the page at `/` sits: comfortable (the start) or compact. Compact only takes effect with a mouse
 * or trackpad; on a touch screen every control keeps the size a finger needs (globals.css, "Compact"). The phone app
 * has its own text size instead.
 */
export type Density = "comfortable" | "compact";

export const DENSITY_KEY = "adboard-density";

export function parseDensity(raw: string | null | undefined): Density {
  return raw === "compact" ? "compact" : "comfortable";
}

/** The phone app never goes compact, whatever the page at `/` in the same browser does. */
export function densityFor(pathname: string, raw: string | null | undefined): Density {
  return pathname === "/m" || pathname.startsWith("/m/") ? "comfortable" : parseDensity(raw);
}

/** Runs in <head>, so the first paint already has the right size. Plain JavaScript; the test runs it against `densityFor`. */
export function densityBootScript(): string {
  return `try{if(localStorage.getItem(${JSON.stringify(DENSITY_KEY)})==="compact"&&!/^\\/m(\\/|$)/.test(location.pathname))document.documentElement.dataset.density="compact"}catch(e){}`;
}

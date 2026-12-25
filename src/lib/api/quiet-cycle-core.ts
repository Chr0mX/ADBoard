/*
 * Pure helpers for the Quiet Mode Loop. The agent owns
 * the timing; the browser only shows how long is left.
 */

export type QuietPhase = "quiet" | "peek";

/** The brief screen-on time between quiet periods, in seconds. */
export const DEFAULT_PEEK_SECONDS = 3;
export const MIN_PEEK_SECONDS = 1;
export const MAX_PEEK_SECONDS = 5;

/** A screen-on field's text to whole seconds, 1 to 5 (the default when empty or not a number). */
export function parsePeekSeconds(text: string): number {
  const n = Number(text.trim());
  if (!Number.isFinite(n) || n <= 0) return DEFAULT_PEEK_SECONDS;
  return Math.min(MAX_PEEK_SECONDS, Math.max(MIN_PEEK_SECONDS, Math.round(n)));
}

export const DEFAULT_INTERVAL_MINUTES = 60;
export const MIN_MINUTES = 1;
export const MAX_MINUTES = 7 * 24 * 60;

export type IntervalUnit = "min" | "h";

/** A number and a unit to whole minutes in range (the default when empty or not a number). */
export function intervalMinutes(value: string, unit: IntervalUnit): number {
  const n = Number(value.trim());
  if (!Number.isFinite(n) || n <= 0) return DEFAULT_INTERVAL_MINUTES;
  const total = Math.round(unit === "h" ? n * 60 : n);
  return Math.min(MAX_MINUTES, Math.max(MIN_MINUTES, total));
}

/** The saved minutes as the field shows them: whole hours as hours, anything else as minutes. */
export function splitInterval(minutes: number): { value: string; unit: IntervalUnit } {
  return minutes >= 60 && minutes % 60 === 0
    ? { value: String(minutes / 60), unit: "h" }
    : { value: String(minutes), unit: "min" };
}

/** "2 h 41 m", "15 m", "40 s" for a number of seconds. */
export function formatLeft(seconds: number): string {
  const total = Math.max(0, Math.round(seconds));
  if (total < 60) return `${total} s`;
  const minutes = Math.ceil(total / 60);
  const hours = Math.floor(minutes / 60);
  const rest = minutes % 60;
  if (hours === 0) return `${rest} m`;
  return rest === 0 ? `${hours} h` : `${hours} h ${rest} m`;
}

/** Seconds left from the agent's phase end and clock, corrected for this browser's clock. */
export function secondsLeft(phaseEndsAt: number, agentNow: number, receivedAtMs: number, nowMs: number): number {
  const elapsed = Math.max(0, (nowMs - receivedAtMs) / 1000);
  return Math.max(0, phaseEndsAt - agentNow - elapsed);
}

/** The line under the toggle. */
export function cycleLine(phase: QuietPhase, left: number): string {
  return phase === "quiet"
    ? `Quiet now · screen on briefly in ${formatLeft(left)}`
    : `Screen on, still muted · quiet again in ${formatLeft(left)}`;
}

/**
 * Poll while anyone is watching: once for the first watcher, then every `ms`, and not at all after the last leaves.
 * `subscribe` is one function for good, as `useSyncExternalStore` needs. Given a new one on each render, React
 * resubscribes each time, and since every first subscription asks at once, each answer caused the next request.
 */
export function pollWhileWatched(poll: () => void, ms: number) {
  const listeners = new Set<() => void>();
  let timer: ReturnType<typeof setInterval> | null = null;
  return {
    subscribe(listener: () => void): () => void {
      listeners.add(listener);
      if (listeners.size === 1) {
        poll();
        timer = setInterval(poll, ms);
      }
      return () => {
        listeners.delete(listener);
        if (listeners.size === 0 && timer) {
          clearInterval(timer);
          timer = null;
        }
      };
    },
    /** Tell the watchers there is something new. */
    notify(): void {
      listeners.forEach((listener) => listener());
    },
  };
}

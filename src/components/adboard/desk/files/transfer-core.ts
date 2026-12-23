/**
 * What the Files transfer tray knows about one operation: where it is going, how far along it is, how long it has
 * run, and the one line of text that says so. Pure, so the arithmetic is tested (transfer-core.test.ts).
 */

export type TransferState = "running" | "done" | "error" | "cancelled";
/** Where the file ends up: on a phone, on this computer, or nowhere (a rename, delete or new folder). */
export type TransferDirection = "to-phone" | "to-pc" | "other";

export interface Transfer {
  id: number;
  label: string;
  state: TransferState;
  dir: TransferDirection;
  detail?: string;
  retry?: () => void;
  /** Stops the operation (running transfers only). */
  cancel?: () => void;
  startedAt: number;
  endedAt?: number;
  /** 0 to 1 over the whole operation; undefined while nothing has reported yet. */
  fraction?: number;
  /** Bytes in the file, when known; with `legs` it gives the speed. */
  sizeBytes?: number;
  /** How many times the file's bytes move (a PC to phone copy reads it from the PC, then sends it: 2). */
  legs?: number;
}

/** Progress of leg `index` (0-based) of `count` equal legs, as a fraction of the whole operation. */
export function legFraction(index: number, count: number, done: number, total: number): number {
  const inner = total > 0 ? Math.min(1, Math.max(0, done / total)) : 0;
  return Math.min(1, (index + inner) / Math.max(1, count));
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return "";
  if (bytes < 1024) return `${Math.round(bytes)} B`;
  const units = ["KB", "MB", "GB"];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value >= 100 ? Math.round(value) : value.toFixed(1)} ${units[unit]}`;
}

export function formatDuration(seconds: number): string {
  const s = Math.max(0, Math.round(seconds));
  if (s < 60) return `${s} s`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m} min ${String(s % 60).padStart(2, "0")} s`;
  return `${Math.floor(m / 60)} h ${String(m % 60).padStart(2, "0")} min`;
}

/** "42%  ·  3.1 MB/s  ·  18 s left" while running; the final word otherwise. */
export function transferLine(t: Transfer, now: number): string {
  if (t.state === "done") return "Done";
  if (t.state === "cancelled") return "Cancelled";
  if (t.state === "error") return "Failed";
  const parts: string[] = [];
  const f = t.fraction;
  if (f === undefined || f <= 0) return "Starting…";
  parts.push(`${Math.min(99, Math.floor(f * 100))}%`);
  const elapsed = Math.max(0.001, (now - t.startedAt) / 1000);
  if (t.sizeBytes && t.legs) {
    const moved = f * t.sizeBytes * t.legs;
    if (elapsed >= 1 && moved > 0) parts.push(`${formatBytes(moved / elapsed)}/s`);
  }
  const remaining = (elapsed * (1 - f)) / f;
  if (elapsed >= 2 && f >= 0.03 && remaining >= 1) parts.push(`${formatDuration(remaining)} left`);
  return parts.join(" · ");
}

/** One sentence for a screen reader: how many are running, done, failed or stopped. */
export function transferSummary(list: Transfer[]): string {
  const count = (state: TransferState) => list.filter((t) => t.state === state).length;
  const bits: string[] = [];
  const running = count("running");
  if (running) bits.push(`${running} running`);
  const done = count("done");
  if (done) bits.push(`${done} done`);
  const failed = count("error");
  if (failed) bits.push(`${failed} failed`);
  const stopped = count("cancelled");
  if (stopped) bits.push(`${stopped} cancelled`);
  return bits.length ? `Transfers: ${bits.join(", ")}.` : "";
}

export const DIRECTION_LABEL: Record<TransferDirection, string> = {
  "to-phone": "To the phone",
  "to-pc": "To this computer",
  other: "",
};

export const DIRECTION_ARROW: Record<TransferDirection, string> = { "to-phone": "↑", "to-pc": "↓", other: "·" };

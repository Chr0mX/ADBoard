import type { HostInfo } from "@/lib/devices/types";

/* What the Hosts page says about the connection to another ADBoard computer. Pure module: runs under `node --test`. */

export function ago(ms: number): string {
  const seconds = Math.max(0, Math.round(ms / 1000));
  if (seconds < 90) return `${seconds} s`;
  const minutes = Math.round(seconds / 60);
  if (minutes < 90) return `${minutes} min`;
  const hours = Math.round(minutes / 60);
  return hours < 48 ? `${hours} h` : `${Math.round(hours / 24)} days`;
}

const times = (n: number, one: string, many: string) => (n === 1 ? `1 ${one}` : `${n} ${many}`);

export interface HostLine {
  /** The first line is about now, the others about earlier. */
  text: string;
  tone: "ok" | "warn" | "muted";
}

/** Now first, then what happened before; nothing for this computer or an agent whose connection is not described. */
export function hostLinkLines(host: HostInfo, now: number): HostLine[] {
  if (host.local) return [];
  const { link, lastSeenMs } = host;
  const heard = lastSeenMs ? `last heard from ${ago(now - lastSeenMs)} ago` : "";
  const lines: HostLine[] = [];
  if (host.status === "offline") {
    lines.push({ text: `Not connected${link?.lostMs ? ` for ${ago(now - link.lostMs)}` : ""}. Its phones come back by themselves when it does.`, tone: "warn" });
  } else if (host.status === "stale") {
    lines.push({ text: `Not answering${heard ? `, ${heard}` : ""}.`, tone: "warn" });
  } else {
    lines.push({ text: [link ? `Connected for ${ago(now - link.connectedMs)}` : "Connected", heard].filter(Boolean).join(", "), tone: "ok" });
  }
  if (!link) return lines;
  const before = [
    link.reconnects > 0 ? `connected again ${times(link.reconnects, "time", "times")}` : "",
    link.silences > 0 ? `stopped answering ${times(link.silences, "time", "times")}${link.silentMs ? ` (last ${ago(now - link.silentMs)} ago)` : ""}` : "",
  ].filter(Boolean);
  if (before.length > 0) lines.push({ text: `Since this controller started it ${before.join(" and ")}.`, tone: "muted" });
  if (!link.events) lines.push({ text: "Its events are not in Events here: update ADBoard on that computer.", tone: "muted" });
  return lines;
}

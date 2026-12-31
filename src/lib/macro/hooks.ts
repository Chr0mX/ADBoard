"use client";

import { agentBaseUrl, agentFetch } from "@/lib/api/auth";

/*
 * Web addresses that start a schedule (`/hooks/macro/{schedule}`). The agent keeps only a hash of each key, so an
 * address is shown once, when it is made.
 */

async function hooks(path: string, method: "GET" | "POST" | "DELETE") {
  const base = agentBaseUrl();
  if (base === null) throw new Error("Web addresses need the ADBoard agent");
  const res = await agentFetch(`${base}/api/macro/hooks${path}`, { method, cache: "no-store" });
  if (res.ok) return res;
  const { error } = (await res.json().catch(() => ({}))) as { error?: string };
  throw new Error(error ?? `ADBoard said ${res.status}`);
}

/** The schedules that have an address. */
export async function hookIds(): Promise<string[]> {
  return ((await (await hooks("", "GET")).json()) as { ids: string[] }).ids;
}

/** A new key for a schedule, and the address it goes with; an older key stops working. */
export async function newHook(schedule: string): Promise<{ address: string; key: string }> {
  const { path, key } = (await (await hooks(`/${encodeURIComponent(schedule)}`, "POST")).json()) as { path: string; key: string };
  return { address: hookAddress(path), key };
}

function hookAddress(path: string) {
  return new URL(path, agentBaseUrl() || window.location.origin).href;
}

/** Where a schedule is called, without its key. */
export function addressOf(schedule: string): string {
  return hookAddress(`/hooks/macro/${encodeURIComponent(schedule)}`);
}

export async function removeHook(schedule: string): Promise<void> {
  await hooks(`/${encodeURIComponent(schedule)}`, "DELETE");
}

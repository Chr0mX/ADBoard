"use client";

import { useSyncExternalStore } from "react";
import { agentBaseUrl, agentFetch } from "@/lib/api/auth";
import type { MacroTab } from "@/lib/macro/core";
import type { AppElement } from "@/lib/macro/flow-core";
import type { Flow, FlowEvent, FlowIssue, FlowLook, FlowRoi, FlowTemplate } from "@/lib/macro/flow-types";

/**
 * The studio's calls to the agent (`/api/macro/*`) and the live feed of what
 * flow runs do (from the events socket). Nothing here decides anything about a
 * run: the agent does.
 */

export class FlowRequestError extends Error {
  status: number;
  /** For a refused conversion. */
  refused: string[];
  constructor(message: string, status: number, refused: string[] = []) {
    super(message);
    this.status = status;
    this.refused = refused;
  }
}

async function post<T>(path: string, body: unknown): Promise<T> {
  const base = agentBaseUrl();
  if (base === null) throw new FlowRequestError("Flow macros need the ADBoard agent", 0);
  const res = await agentFetch(`${base}/api/macro/${path}`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
  if (!res.ok) {
    let message = `ADBoard said ${res.status}`;
    let refused: string[] = [];
    try {
      const data = (await res.json()) as { error?: string; refused?: string[] };
      message = data.error ?? message;
      refused = data.refused ?? [];
    } catch {
      // keep the status
    }
    throw new FlowRequestError(message, res.status, refused);
  }
  return (await res.json()) as T;
}

export const validateFlow = (flow: Flow) => post<{ ok: boolean; issues: FlowIssue[] }>("validate", { flow });

export const convertTab = (tab: MacroTab) => post<{ flow: Flow; warnings: string[] }>("convert", { tab });

export interface Snapshot {
  snapshotId: string;
  width: number;
  height: number;
  /** `data:image/png;base64,…` */
  image: string;
}

export const takeSnapshot = (deviceId: string) => post<Snapshot>("snapshot", { deviceId });

export interface Preview {
  lines: Array<{ text: string; box: FlowRoi; confidence?: number | null }>;
  matches: Array<{ text: string; similarity: number; confidence?: number | null; box: FlowRoi; line: number }>;
  /** The app's elements, when looking for one. */
  nodes?: AppElement[];
}

/** What is there, and where `look` finds its target: with the same reading and matching as a run. */
export const previewSnapshot = (snapshotId: string, look: FlowLook) => post<Preview>("preview", { snapshotId, ...look });

/** That part of the screenshot as the picture a step looks for. */
export const cutPicture = (snapshotId: string, roi: FlowRoi) => post<FlowTemplate>("template", { snapshotId, roi });

/* ------------------------------ events ------------------------------ */

const KEPT_PER_PHONE = 60;
const NONE: FlowEvent[] = [];
const byPhone = new Map<string, FlowEvent[]>();
const listeners = new Set<() => void>();

/** A `macro_flow` frame from the events socket. */
export function receiveFlowEvent(event: FlowEvent) {
  const kept = byPhone.get(event.deviceId) ?? NONE;
  // A new run starts a new trace; repeated looks replace each other.
  const same = kept[kept.length - 1];
  const sameRun = same?.runId === event.runId;
  const replace = sameRun && event.state === "looking" && same.state === "looking" && same.stepId === event.stepId;
  const next = !sameRun ? [event] : replace ? [...kept.slice(0, -1), event] : [...kept, event].slice(-KEPT_PER_PHONE);
  byPhone.set(event.deviceId, next);
  listeners.forEach((listener) => listener());
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** What the latest flow run on `deviceId` did, oldest first. */
export function useFlowEvents(deviceId: string | null): FlowEvent[] {
  return useSyncExternalStore(subscribe, () => (deviceId ? (byPhone.get(deviceId) ?? NONE) : NONE), () => NONE);
}

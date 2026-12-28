/** This node's mode, the saved controllers and the Shizuku release: the agent calls behind Settings and Tweaks. */

import { agentBaseUrl, agentFetch } from "@/lib/api/auth";
import { httpErrorMessage } from "@/lib/api/http-error";
import type { SyncChoice, SyncDirection, SyncItem, SyncOutcome } from "@/lib/desk/controller-sync";
import type { NodeMode } from "@/lib/desk/node-core";

export type { NodeMode } from "@/lib/desk/node-core";

export interface ControllerLink {
  state: string;
  failures: number;
  connections: number;
  lastError?: string | null;
  lastConnectedMs?: number | null;
}

export interface NodeInfo {
  mode: NodeMode;
  source: "cli" | "env" | "saved" | "default";
  locked: boolean;
  hostName: string;
  hostId: string;
  version: string;
  protocol: number;
  uptimeSecs: number;
  browsers: number;
  agents: number;
  mcpEnabled: boolean;
  link: ControllerLink | null;
  uplink: string | null;
  uplinkFromEnv: boolean;
  httpBase: string;
  httpBaseLocked: boolean;
}

export interface Controller {
  id: string;
  name: string;
  url: string;
  hasToken: boolean;
  enabled: boolean;
  tlsVerify: boolean;
  timeoutSecs: number;
  notes: string;
  tags: string[];
}

/** Absent fields keep what is saved; `token: ""` removes the token. */
export type ControllerInput = Partial<Omit<Controller, "id" | "hasToken">> & { token?: string };

export interface Probe {
  reachable: boolean;
  latencyMs: number | null;
  mode: string | null;
  version: string | null;
  protocol: number | null;
  compatible: "yes" | "no" | "unknown";
  auth: "ok" | "rejected" | "none" | "notSent";
  error: string | null;
}

async function call<T>(method: string, path: string, body?: unknown): Promise<T> {
  const base = agentBaseUrl();
  if (base === null) throw new Error("ADBoard is not connected to an agent.");
  const res = await agentFetch(`${base}${path}`, {
    method,
    cache: "no-store",
    headers: body === undefined ? undefined : { "Content-Type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  if (!res.ok) throw new Error(httpErrorMessage(res.status, await res.text(), `request failed: ${res.status}`));
  if (res.status === 204) return undefined as T;
  return (await res.json()) as T;
}

export const getNode = () => call<NodeInfo>("GET", "/api/node");
export const putNode = (body: { mode?: NodeMode; httpBase?: string }) => call<NodeInfo>("PUT", "/api/node", body);
export const listControllers = () => call<Controller[]>("GET", "/api/controllers");
export const addController = (input: ControllerInput) => call<Controller>("POST", "/api/controllers", input);
export const updateController = (id: string, input: ControllerInput) =>
  call<Controller>("PATCH", `/api/controllers/${encodeURIComponent(id)}`, input);
export const removeController = (id: string) => call<void>("DELETE", `/api/controllers/${encodeURIComponent(id)}`);
export const compareController = (id: string) => call<{ items: SyncItem[] }>("POST", `/api/controllers/${encodeURIComponent(id)}/compare`, {});
export const syncController = (id: string, direction: SyncDirection, items: SyncChoice[]) =>
  call<{ items: SyncOutcome[] }>("POST", `/api/controllers/${encodeURIComponent(id)}/sync`, { direction, items });
export const testController = (id: string) => call<Probe>("POST", `/api/controllers/${encodeURIComponent(id)}/test`, {});

export interface ShizukuRelease {
  tag: string;
  file: string;
  cached: boolean;
  warning: string | null;
}

export const fetchShizukuRelease = () => call<ShizukuRelease>("POST", "/api/shizuku/release", {});

export interface NodeEvent {
  id: number;
  at: number;
  summary: string;
  severity: string;
}

/** The newest events of this node (Global Admin). */
export async function getEvents(limit: number): Promise<NodeEvent[]> {
  return (await call<{ events?: NodeEvent[] }>("GET", `/api/events?limit=${limit}`)).events ?? [];
}

"use client";

import { isGlobalAdminSession } from "@/lib/access/session-flags";
import { useSyncExternalStore } from "react";
import { agentBaseUrl, agentFetch } from "@/lib/api/auth";
import { alertSoundOn, playAlertSound } from "@/lib/events/alert-sound";
import { channelState, type ChannelId, type ChannelStatus, type HealthLimits } from "@/lib/events/settings-core";

/**
 * Event history and notifications, kept by the agent (`/api/events`,
 * `/api/notifications`). The browser never sees an address or a token it can
 * send to: only whether one is set.
 */

export type Severity = "debug" | "info" | "warning" | "error" | "critical";
export const SEVERITIES: Severity[] = ["debug", "info", "warning", "error", "critical"];

export type EventCategory = "device" | "macro" | "app" | "scrcpy" | "health" | "adb" | "system" | "notification";

export const CATEGORY_LABEL: Record<EventCategory, string> = {
  device: "Phones",
  macro: "Macros",
  app: "Apps & installs",
  scrcpy: "Live screen",
  health: "Phone health",
  adb: "ADB",
  system: "ADBoard",
  notification: "Notifications",
};

export interface AppEvent {
  id: number;
  at: number;
  category: EventCategory;
  kind: string;
  severity: Severity;
  deviceId?: string;
  deviceName?: string;
  source: string;
  summary: string;
  detail?: string;
  runId?: string;
  meta?: Record<string, unknown>;
  /** Identical events folded into this one. */
  repeats?: number;
  lastAt?: number;
  /** The other ADBoard computer it happened on; missing for this one. */
  host?: string;
  hostName?: string;
}

export interface EventQuery {
  q?: string;
  /** Lowest severity shown. */
  severity?: Severity;
  category?: string;
  device?: string;
  run?: string;
  /** Another ADBoard computer's id, or `local`. */
  host?: string;
  since?: number;
  until?: number;
  before?: number;
  limit?: number;
}

export interface EventPage {
  events: AppEvent[];
  total: number;
  hasMore: boolean;
  nextBefore?: number;
}

export interface EventSummary {
  since: number;
  total: number;
  latestId: number;
  bySeverity: Partial<Record<Severity, number>>;
  byCategory: Partial<Record<EventCategory, number>>;
  macroRuns: { done: number; failed: number; stopped: number };
  problemDevices: Record<string, number>;
  recentProblems: AppEvent[];
}

export type NotifyLevel = "off" | "info" | "warning" | "error" | "critical";

export interface Retention {
  maxEvents: number;
  /** 0 keeps events until maxEvents pushes them out. */
  maxDays: number;
}

export interface DeliveryStatus extends ChannelStatus {
  lastAttemptAt?: number;
  dropped: number;
  /** Held back by the cooldown, and by quiet hours, on every channel. */
  suppressed: number;
  quiet?: number;
  queued: number;
}

/** What each channel says about itself. Addresses and tokens never come back from ADBoard. */
export interface NotifyChannels {
  webhook: { enabled: boolean; urlSet: boolean; urlHint?: string | null; secretSet: boolean; headerNames: string[]; status?: DeliveryStatus };
  ntfy: { enabled: boolean; server: string; topicSet: boolean; topicHint?: string | null; tokenSet: boolean; status?: DeliveryStatus };
  telegram: { enabled: boolean; botTokenSet: boolean; chatIdSet: boolean; chatIdHint?: string; status?: DeliveryStatus };
  browsers: { enabled: boolean; count: number; status?: DeliveryStatus };
}

/** Missing fields stay as they are; "" removes a value. A header without `value` keeps the saved one. */
export interface ChannelUpdate {
  webhook?: { enabled?: boolean; url?: string; secret?: string; headers?: Array<{ name: string; value?: string }> };
  ntfy?: { enabled?: boolean; server?: string; topic?: string; token?: string };
  telegram?: { enabled?: boolean; botToken?: string; chatId?: string };
  browsers?: { enabled?: boolean };
}

export interface QuietHours {
  enabled: boolean;
  /** HH:MM on the ADBoard computer's clock. */
  start: string;
  end: string;
  /** The lowest severity still sent, `off` for nothing. */
  allow: "off" | "warning" | "error" | "critical";
}

export interface NotificationSettings {
  /** Discord on or off; every other channel has its own switch. */
  enabled: boolean;
  webhookSet: boolean;
  /** Last digits of the webhook id, e.g. "…5678". */
  webhookHint?: string;
  categories: Partial<Record<EventCategory, NotifyLevel>>;
  detail: "brief" | "full";
  cooldownSecs: number;
  /** 0 sends every drop; else only phones offline this long (and their return). */
  offlineAlertMins: number;
  history: Retention;
  /** Discord's delivery. */
  status: DeliveryStatus;
  /* Missing from an ADBoard before these existed. */
  channels?: NotifyChannels;
  quietHours?: QuietHours;
  quietNow?: boolean;
  /** HH:MM now on the ADBoard computer. */
  clock?: string;
  health?: HealthLimits;
  healthDefaults?: HealthLimits;
}

export interface MacroStats {
  name: string;
  tabId?: string;
  runs: number;
  done: number;
  failed: number;
  stopped: number;
  /** done / runs, 0–1. */
  successRate: number;
  /** Average length of finished runs. */
  avgSeconds?: number;
  lastAt: number;
  lastStatus: "done" | "failed" | "stopped";
  /** The steps that fail most (up to 3). */
  failingSteps: Array<{ step?: number; count: number; lastReason: string }>;
  failedPhones: Record<string, number>;
}

export type NotificationUpdate = Partial<Omit<NotificationSettings, "webhookSet" | "webhookHint" | "status" | "channels" | "quietNow" | "clock">> & {
  /** "" removes the webhook. */
  webhookUrl?: string;
  channels?: ChannelUpdate;
};

/** Every channel with an address, and how it is doing. */
export function channelStates(settings: NotificationSettings) {
  const c = settings.channels;
  const row = (id: ChannelId, ready: boolean, enabled: boolean, status: DeliveryStatus | undefined) => ({ id, state: channelState(ready, enabled, status), status });
  return [
    row("discord", settings.webhookSet, settings.enabled, settings.status),
    ...(c
      ? [
          row("ntfy", c.ntfy.topicSet, c.ntfy.enabled, c.ntfy.status),
          row("telegram", c.telegram.botTokenSet && c.telegram.chatIdSet, c.telegram.enabled, c.telegram.status),
          row("webhook", c.webhook.urlSet, c.webhook.enabled, c.webhook.status),
          row("browsers", c.browsers.count > 0, c.browsers.enabled, c.browsers.status),
        ]
      : []),
  ];
}

export const NO_AGENT = "Event history and notifications need the ADBoard agent";

function base() {
  const url = agentBaseUrl();
  if (url === null) throw new Error(NO_AGENT);
  return url;
}

async function json<T>(res: Response): Promise<T> {
  if (!res.ok) {
    let message = `ADBoard said ${res.status}`;
    try {
      const body = (await res.json()) as { error?: string };
      message = body.error ?? message;
    } catch {
      // keep the status
    }
    throw new Error(message);
  }
  return (await res.json()) as T;
}

export function hasAgent() {
  return agentBaseUrl() !== null;
}

export async function fetchEvents(query: EventQuery): Promise<EventPage> {
  const params = new URLSearchParams();
  for (const [key, value] of Object.entries(query)) {
    if (value !== undefined && value !== "" && value !== null) params.set(key, String(value));
  }
  return json(await agentFetch(`${base()}/api/events?${params}`, { cache: "no-store" }));
}

export async function fetchSummary(since: number): Promise<EventSummary> {
  return json(await agentFetch(`${base()}/api/events/summary?since=${since}`, { cache: "no-store" }));
}

/** Per-macro run results since `since`, worst first. */
export async function fetchMacroStats(since: number): Promise<MacroStats[]> {
  return json(await agentFetch(`${base()}/api/events/macros?since=${since}`, { cache: "no-store" }));
}

export async function clearEvents(before?: number): Promise<{ removed: number }> {
  return json(
    await agentFetch(`${base()}/api/events/clear`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(before ? { before } : {}),
    }),
  );
}

export async function fetchNotifications(): Promise<NotificationSettings> {
  return json(await agentFetch(`${base()}/api/notifications`, { cache: "no-store" }));
}

export async function saveNotifications(update: NotificationUpdate): Promise<NotificationSettings> {
  return json(
    await agentFetch(`${base()}/api/notifications`, {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(update),
    }),
  );
}

/** Send a test message on one channel, with the values in `draft` before they are saved. */
export async function testNotification(channel: ChannelId, draft: { webhookUrl?: string; channels?: ChannelUpdate } = {}): Promise<string> {
  const res = await agentFetch(`${base()}/api/notifications/test`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ channel, ...draft }),
  });
  const body = (await res.json().catch(() => ({}))) as { ok?: boolean; message?: string; error?: string };
  if (!res.ok || !body.ok) throw new Error(body.error ?? `ADBoard said ${res.status}`);
  return body.message ?? "Sent";
}

/* --------------------- unseen problems (header badge) --------------------- */

const SEEN_KEY = "adboard-events-seen";
const POLL_MS = 30_000;

interface Alerts {
  /** Warnings and errors newer than the last visit to Events. */
  unseen: number;
  worst: Severity | null;
  latestId: number;
}

let alerts: Alerts = { unseen: 0, worst: null, latestId: 0 };
const listeners = new Set<() => void>();
let timer: ReturnType<typeof setTimeout> | null = null;
/** The newest event when a sound was last considered; null until the first look, which is never news. */
let soundedUpTo: number | null = null;

/** One sound for everything new, unless quiet hours hold it back. */
async function sound(fresh: AppEvent[], latestId: number) {
  const news = soundedUpTo === null ? [] : fresh.filter((e) => e.id > soundedUpTo!);
  soundedUpTo = latestId;
  if (news.length === 0 || !alertSoundOn()) return;
  const rank = (s: Severity) => SEVERITIES.indexOf(s);
  const worst = news.reduce((w, e) => (rank(e.severity) > rank(w) ? e.severity : w), news[0].severity);
  const settings = await fetchNotifications().catch(() => null);
  const allow = settings?.quietHours?.allow;
  if (settings?.quietNow && (allow === "off" || (allow && rank(worst) < rank(allow)))) return;
  playAlertSound(worst);
}

function readSeen() {
  try {
    return Number(localStorage.getItem(SEEN_KEY) ?? 0) || 0;
  } catch {
    return 0;
  }
}

async function poll() {
  // The event log is a Global Admin's: nobody else is asked for it.
  if (!isGlobalAdminSession()) return;
  try {
    const summary = await fetchSummary(Date.now() - 7 * 86_400_000);
    const seen = readSeen();
    const fresh = summary.recentProblems.filter((e) => e.id > seen);
    void sound(summary.recentProblems, summary.latestId);
    const rank = (s: Severity) => SEVERITIES.indexOf(s);
    const worst = fresh.reduce<Severity | null>((w, e) => (w === null || rank(e.severity) > rank(w) ? e.severity : w), null);
    const next = { unseen: fresh.length, worst, latestId: summary.latestId };
    if (JSON.stringify(next) !== JSON.stringify(alerts)) {
      alerts = next;
      listeners.forEach((l) => l());
    }
  } catch {
    // Agent unreachable: keep the last count.
  }
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  if (!timer && hasAgent()) {
    const loop = async () => {
      // With the sound on, a page in the background listens too.
      if (document.visibilityState === "visible" || alertSoundOn()) await poll();
      timer = setTimeout(loop, POLL_MS);
    };
    void loop();
  }
  return () => {
    listeners.delete(listener);
    if (listeners.size === 0 && timer) {
      clearTimeout(timer);
      timer = null;
    }
  };
}

/** Recent problems not yet looked at (up to 5), for the Events tab. */
export function useEventAlerts(): Alerts {
  return useSyncExternalStore(subscribe, () => alerts, () => alerts);
}

/** The user looked at everything up to `latestId`. */
export function markEventsSeen(latestId: number) {
  try {
    localStorage.setItem(SEEN_KEY, String(Math.max(latestId, readSeen())));
  } catch {
    // private mode: the badge just stays
  }
  if (alerts.unseen !== 0) {
    alerts = { ...alerts, unseen: 0, worst: null };
    listeners.forEach((l) => l());
  }
}

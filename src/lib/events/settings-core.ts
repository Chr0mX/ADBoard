/*
 * Notification settings, health limits and automatic rules as the pages show them: labels, states and checks.
 * Pure module: runs under `node --test`.
 */

export type ChannelId = "discord" | "webhook" | "ntfy" | "telegram" | "browsers";

export interface ChannelStatus {
  lastOkAt?: number;
  lastError?: string;
  lastErrorAt?: number;
  sent: number;
  failed: number;
}

export type ChannelState = "unset" | "off" | "on" | "failing";

/** What a channel's row says. `ready`: it has an address to send to. */
export function channelState(ready: boolean, enabled: boolean, status: ChannelStatus | undefined): ChannelState {
  if (!ready) return "unset";
  if (!enabled) return "off";
  return status?.lastError && (status.lastErrorAt ?? 0) > (status.lastOkAt ?? 0) ? "failing" : "on";
}

export function channelStateText(state: ChannelState, status: ChannelStatus | undefined): string {
  if (state === "unset") return "Not set up";
  if (state === "off") return "Off";
  const sent = status?.sent ? `, ${status.sent} sent` : "";
  return state === "failing" ? `Failing${sent}` : `On${sent}`;
}

/* ------------------------------ this browser ------------------------------ */

export type PushSupport = "ok" | "insecure" | "home-screen" | "unsupported";

/** Can this page get notifications while it is closed? */
export function pushSupport(env: { secure: boolean; worker: boolean; push: boolean; ios: boolean; standalone: boolean }): PushSupport {
  if (!env.secure) return "insecure";
  if (env.worker && env.push) return "ok";
  // iPhones and iPads offer it only to an app on the Home Screen.
  return env.ios && !env.standalone ? "home-screen" : "unsupported";
}

/** "Chrome on Windows", for the list of browsers. */
export function browserLabel(userAgent: string): string {
  const has = (word: RegExp) => word.test(userAgent);
  const browser = has(/Edg\//)
    ? "Edge"
    : has(/OPR\//)
      ? "Opera"
      : has(/SamsungBrowser\//)
        ? "Samsung Internet"
        : has(/Firefox\/|FxiOS\//)
          ? "Firefox"
          : has(/Chrome\/|CriOS\//)
            ? "Chrome"
            : has(/Safari\//)
              ? "Safari"
              : "Browser";
  const system = has(/iPhone/)
    ? "iPhone"
    : has(/iPad/)
      ? "iPad"
      : has(/Android/)
        ? "Android"
        : has(/Windows/)
          ? "Windows"
          : has(/Mac OS X/)
            ? "Mac"
            : has(/CrOS/)
              ? "ChromeOS"
              : has(/Linux/)
                ? "Linux"
                : "";
  return system ? `${browser} on ${system}` : browser;
}

/* ------------------------------ health limits ------------------------------ */

/** 0 turns a limit off. */
export interface HealthLimits {
  batteryHotC: number;
  batteryLowPct: number;
  storageLowPct: number;
  storageLowGb: number;
  streamStallSecs: number;
  minFps: number;
}

export const HEALTH_FIELDS: Array<{ id: keyof HealthLimits; label: string; hint: string; choices: number[]; text: (value: number) => string }> = [
  { id: "batteryHotC", label: "Battery temperature", hint: "The battery of a phone is at or above", choices: [38, 40, 42, 45, 48, 50], text: (n) => `${n} °C` },
  { id: "batteryLowPct", label: "Battery level", hint: "The phone is not charging and is at or under", choices: [5, 10, 15, 20, 30], text: (n) => `${n}%` },
  { id: "storageLowPct", label: "Free storage, share", hint: "Free space is at or under this share of the phone's storage", choices: [5, 10, 15, 20], text: (n) => `${n}%` },
  { id: "storageLowGb", label: "Free storage, size", hint: "Or under this size, whichever comes first", choices: [1, 2, 5, 10], text: (n) => `${n} GB` },
  { id: "streamStallSecs", label: "Live screen stands still", hint: "Somebody watches, the phone was touched, and no new picture came for", choices: [10, 20, 30, 60, 120], text: (n) => `${n} s` },
  { id: "minFps", label: "Live screen crawls", hint: "A live screen that was fluent falls under", choices: [2, 3, 5, 10], text: (n) => `${n} pictures a second` },
];

/* ------------------------------ automatic rules ------------------------------ */

export type RuleAction =
  | { type: "relaunch"; package?: string }
  | { type: "restartVideo" }
  | { type: "reconnectAdb" }
  | { type: "pauseMacro" }
  | { type: "runScript"; scriptId: string };

export interface Rule {
  id: string;
  name: string;
  enabled: boolean;
  trigger: { kind: string; devices: string[]; groups: string[]; package?: string };
  action: RuleAction;
  cooldownSecs: number;
  maxPerHour: number;
}

export const TRIGGER_LABEL: Record<string, string> = {
  "app.crashed": "An app crashes",
  "macro.failed": "A macro fails",
  "scrcpy.failed": "The live screen stops",
  "health.stream_stalled": "The live screen stands still",
  "health.fps_low": "The live screen crawls",
  "health.battery_hot": "The battery is hot",
  "health.battery_low": "The battery is low",
  "health.storage_low": "Storage is nearly full",
  "device.connected": "A phone connects for the first time",
  "device.reconnected": "A phone is back online",
  "device.disconnected": "A phone disconnects",
  "device.offline_long": "A phone stays offline",
};

export const ACTION_LABEL: Record<RuleAction["type"], string> = {
  relaunch: "Close and open an app",
  restartVideo: "Start the live screen again",
  reconnectAdb: "Reconnect ADB",
  pauseMacro: "Stop the macro and turn off its schedules",
  runScript: "Play a Shell Automation script",
};

/** The actions that make sense after `trigger`. */
export function actionsFor(trigger: string): Array<RuleAction["type"]> {
  // A phone that is gone can only be asked for a new connection.
  if (trigger === "device.disconnected" || trigger === "device.offline_long") return ["reconnectAdb"];
  const all: Array<RuleAction["type"]> = ["relaunch", "restartVideo", "reconnectAdb", "runScript"];
  return trigger === "macro.failed" ? [...all, "pauseMacro"] : all;
}

const PACKAGE = /^[A-Za-z][A-Za-z0-9_]*(\.[A-Za-z0-9_]+)+$/;

/** Why the rule cannot be saved, or null. ADBoard checks it again. */
export function ruleProblem(rule: Rule): string | null {
  const { trigger, action } = rule;
  if (trigger.package && !PACKAGE.test(trigger.package)) return "The app that crashes needs its package name, like com.example.app.";
  if (action.type === "relaunch") {
    if (action.package && !PACKAGE.test(action.package)) return "The app to open needs its package name, like com.example.app.";
    if (!action.package && trigger.kind !== "app.crashed") return "Say which app to open.";
  }
  if (action.type === "runScript" && !action.scriptId) return "Choose a script.";
  if (!actionsFor(trigger.kind).includes(action.type)) return "Choose what to do.";
  return null;
}

/** "When an app crashes: close and open it." without the phones. */
export function describeRule(rule: Rule, scripts: ReadonlyArray<{ id: string; name: string }>): string {
  const { trigger, action } = rule;
  const lower = (text: string) => text.charAt(0).toLowerCase() + text.slice(1);
  const event = trigger.kind === "app.crashed" && trigger.package ? `${trigger.package} crashes` : lower(TRIGGER_LABEL[trigger.kind] ?? trigger.kind);
  const what =
    action.type === "relaunch"
      ? `close and open ${action.package ?? "it"}`
      : action.type === "runScript"
        ? `play “${scripts.find((s) => s.id === action.scriptId)?.name ?? "a deleted script"}”`
        : lower(ACTION_LABEL[action.type]);
  return `When ${event}: ${what}`;
}

/** A rule's name when nobody gave it one: what it does. */
export function defaultRuleName(rule: Rule, scripts: ReadonlyArray<{ id: string; name: string }>): string {
  const { trigger, action } = rule;
  if (action.type === "runScript") return (scripts.find((s) => s.id === action.scriptId)?.name ?? "Play a script").slice(0, 60);
  const app = action.type === "relaunch" ? (action.package ?? trigger.package) : undefined;
  return (app ? `Reopen ${app}` : ACTION_LABEL[action.type]).slice(0, 60);
}

/** "3 phones", "Rack A", "Every phone". */
export function describeScope(rule: Rule, phones: ReadonlyArray<{ id: string; name: string }>, groups: ReadonlyArray<{ id: string; name: string }>): string {
  const name = (list: ReadonlyArray<{ id: string; name: string }>, id: string, gone: string) => list.find((x) => x.id === id)?.name ?? gone;
  const named = [
    ...rule.trigger.groups.map((id) => name(groups, id, "a deleted group")),
    ...rule.trigger.devices.map((id) => name(phones, id, "a removed phone")),
  ];
  if (named.length === 0) return "Every phone";
  return named.length <= 3 ? named.join(", ") : `${named.slice(0, 2).join(", ")} and ${named.length - 2} more`;
}

export const PAUSES: Array<{ secs: number; label: string }> = [
  { secs: 60, label: "1 minute" },
  { secs: 300, label: "5 minutes" },
  { secs: 600, label: "10 minutes" },
  { secs: 1800, label: "30 minutes" },
  { secs: 3600, label: "1 hour" },
  { secs: 6 * 3600, label: "6 hours" },
];

export const pauseLabel = (secs: number) => PAUSES.find((p) => p.secs === secs)?.label ?? (secs % 60 ? `${secs} seconds` : `${secs / 60} minutes`);

/**
 * What the Schedules page says and checks: plain-English timing, warnings, filters, and the form's draft. Pure: runs
 * under `node --test`. The schedules themselves, and what they mean to the agent, are in `automation.ts`.
 */
import {
  CRON_SHORTCUTS,
  DEFAULT_COOLDOWN_SECS,
  DEFAULT_DELAY_SECS,
  EVENT_AT,
  MAX_COOLDOWN_SECS,
  MAX_DELAY_SECS,
  MAX_EVERY_MINUTES,
  MIN_COOLDOWN_SECS,
  MIN_EVERY_MINUTES,
  cronError,
  nextRunAt,
  parseCron,
  type MacroSchedule,
  type ScheduleEvent,
  type ScheduleTarget,
} from "./automation";

/* ------------------------------ the pages of Macros ------------------------------ */

export const MACRO_VIEWS = [
  { id: "macros", label: "Macros" },
  { id: "queue", label: "Queue" },
  { id: "schedules", label: "Schedules" },
  { id: "phones", label: "Phones" },
] as const;
export type MacroView = (typeof MACRO_VIEWS)[number]["id"];

/** The queue, the schedules and each phone's macro are the Global Admin's (the agent refuses anyone else). */
export function visibleMacroViews(isGlobalAdmin: boolean) {
  return isGlobalAdmin ? MACRO_VIEWS : MACRO_VIEWS.filter((view) => view.id === "macros");
}

/** The remembered page, or Macros when there is none or this person may not open it. */
export function macroViewFrom(stored: string | null, isGlobalAdmin: boolean): MacroView {
  return visibleMacroViews(isGlobalAdmin).find((view) => view.id === stored)?.id ?? "macros";
}

/* ------------------------------ words for times ------------------------------ */

const two = (n: number) => String(n).padStart(2, "0");
const DAYS = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const SHORT_DAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTH_NAMES = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

function list(words: string[]): string {
  return words.length < 2 ? (words[0] ?? "") : `${words.slice(0, -1).join(", ")} and ${words[words.length - 1]}`;
}
function ordinal(n: number): string {
  const tail = n % 100 >= 11 && n % 100 <= 13 ? "th" : (["th", "st", "nd", "rd"][n % 10] ?? "th");
  return `${n}${tail}`;
}
/** The gap when the numbers are evenly spaced (at least three of them), else null. */
function stepOf(sorted: number[]): number | null {
  if (sorted.length < 3) return null;
  const step = sorted[1] - sorted[0];
  return sorted.every((n, i) => i === 0 || n - sorted[i - 1] === step) ? step : null;
}

/** "Weekdays at 08:00" for `0 8 * * 1-5`; null when there is no short way to say it. */
export function describeCron(expression: string): string | null {
  let cron;
  try {
    cron = parseCron(expression);
  } catch {
    return null;
  }
  const sorted = (set: Set<number>) => [...set].sort((a, b) => a - b);
  const minutes = sorted(cron.minutes);
  const hours = sorted(cron.hours);
  const days = sorted(cron.days);
  const months = sorted(cron.months);
  const weekdays = sorted(cron.weekdays);

  const everyDate = days.length === 31;
  const everyWeekday = weekdays.length === 7;
  // With both day fields set a day matches if either does: that has no short name.
  if (!everyDate && !everyWeekday) return null;
  const weekdayKey = weekdays.join();
  const onDays = everyWeekday && everyDate ? "" : !everyWeekday ? (weekdayKey === "1,2,3,4,5" ? "on weekdays" : weekdayKey === "0,6" ? "on weekends" : `on ${weekdays.length === 1 ? `${DAYS[weekdays[0]]}s` : list(weekdays.map((d) => SHORT_DAYS[d]))}`) : days.length > 4 ? null : `on the ${list(days.map(ordinal))} of the month`;
  if (onDays === null || months.length > 4 && months.length < 12) return null;
  const inMonths = months.length === 12 ? "" : ` in ${list(months.map((m) => MONTH_NAMES[m - 1]))}`;

  // Only certain hours: as a span ("08:00–18:59") when they follow each other.
  const allHours = hours.length === 24;
  const hourStep = stepOf(hours);
  const lead = (text: string) => `${text}${onDays ? ` ${onDays}` : ""}${inMonths}`;

  if (minutes.length === 1) {
    const at = (h: number) => `${two(h)}:${two(minutes[0])}`;
    if (allHours) return lead(minutes[0] === 0 ? "Every hour" : `Every hour at :${two(minutes[0])}`);
    if (hourStep && hours.length > 3) {
      // `*/2` and the like cover the whole day; anything else says from when to when.
      const wholeDay = hours[0] < hourStep && 24 % hourStep === 0 && hours.length === 24 / hourStep;
      return lead(`Every ${hourStep === 1 ? "hour" : `${hourStep} hours`}${wholeDay && hours[0] === 0 && minutes[0] === 0 ? "" : `, ${at(hours[0])}–${at(hours[hours.length - 1])}`}`);
    }
    if (hours.length > 4) return null;
    const times = `at ${list(hours.map(at))}`;
    const start = onDays === "" ? "Every day" : onDays.slice(3);
    return `${start[0].toUpperCase()}${start.slice(1)} ${times}${inMonths}`;
  }
  const minuteStep = minutes.length === 60 ? 1 : minutes.length === 2 && minutes[1] - minutes[0] === 30 ? 30 : stepOf(minutes);
  if (!minuteStep || minutes[0] !== 0 || minutes.length !== 60 / minuteStep) return null;
  const every = `Every ${minuteStep === 1 ? "minute" : `${minuteStep} minutes`}`;
  if (allHours) return lead(every);
  if (hours.length === 1 || hourStep === 1 || (hours.length === 2 && hours[1] - hours[0] === 1)) {
    return lead(`${every}, ${two(hours[0])}:00–${two(hours[hours.length - 1])}:59`);
  }
  return null;
}

export function spanText(secs: number): string {
  if (secs > 0 && secs % 3600 === 0) return `${secs / 3600} h`;
  if (secs > 0 && secs % 60 === 0) return `${secs / 60} min`;
  return `${secs} s`;
}

/** When a schedule runs: words first, and the raw detail beside them. */
export function describeWhen(s: MacroSchedule, date: (ms: number) => string): { text: string; detail?: string } {
  if (s.event) {
    const again = `not again for ${spanText(s.event.cooldownSecs ?? DEFAULT_COOLDOWN_SECS)}`;
    if (s.event.on === "webhook") return { text: "Webhook trigger", detail: again };
    const wait = ` · wait ${spanText(s.event.delaySecs ?? DEFAULT_DELAY_SECS)}`;
    return { text: `${s.event.on === "connected" ? "When any phone connects" : `When ${s.event.package || "any app"} crashes`}${wait}`, detail: again };
  }
  if (s.kind === "cron") {
    const raw = (s.cron ?? "").trim();
    if (cronError(raw)) return { text: "Cron expression with a mistake", detail: raw };
    return { text: describeCron(raw) ?? "At the times of a cron expression", detail: raw };
  }
  if (s.kind === "every") return { text: `Every ${s.everyMinutes} min`, detail: `from ${date(s.at)}` };
  return { text: `Once, ${date(s.at)}` };
}

/** "in 2 h 5 min". */
export function countdown(at: number, now: number): string {
  const minutes = Math.round((at - now) / 60_000);
  if (minutes < 1) return "any moment now";
  if (minutes < 60) return `in ${minutes} min`;
  const hours = Math.floor(minutes / 60);
  if (hours < 48) return `in ${hours} h${minutes % 60 ? ` ${minutes % 60} min` : ""}`;
  return `in ${Math.round(hours / 24)} days`;
}

export function offsetText(minutes: number): string {
  const all = Math.abs(minutes);
  return `UTC${minutes < 0 ? "−" : "+"}${Math.floor(all / 60)}${all % 60 ? `:${two(all % 60)}` : ""}`;
}

/** Said when this browser and the ADBoard computer are in different time zones; null when they are not. */
export function clockNote(hostOffset: number | null, browserOffset: number): string | null {
  if (hostOffset === null || hostOffset === browserOffset) return null;
  return `ADBoard's computer is at ${offsetText(hostOffset)}, this browser at ${offsetText(browserOffset)}. Cron times follow ADBoard's clock; the times shown here are yours.`;
}

/* ------------------------------ state of a schedule ------------------------------ */

export type ScheduleState = "active" | "paused" | "finished";

/** A one-off that has run is finished: switched on, but it never starts again. */
export function stateOf(s: MacroSchedule): ScheduleState {
  if (!s.enabled) return "paused";
  return s.kind === "once" && s.lastRunAt !== undefined ? "finished" : "active";
}

export interface LastRun {
  state: "started" | "skipped" | "other";
  text: string;
}
/** The agent's note about the last run, as a state and the rest of the sentence. */
export function lastRun(result: string | undefined): LastRun | null {
  if (!result) return null;
  const skipped = /^Skipped:\s*(.+)$/.exec(result);
  if (skipped) return { state: "skipped", text: skipped[1] };
  return { state: result.startsWith("Started") ? "started" : "other", text: result };
}

export interface TargetTab {
  id: string;
  name: string;
  targetIds: string[];
}
export interface TargetPhone {
  id: string;
  status: string;
}

export function targetName(target: ScheduleTarget, tabs: readonly TargetTab[]): string {
  if (target.kind === "queue") return "Macro Queue";
  return tabs.find((tab) => tab.id === target.tabId)?.name ?? "Deleted macro";
}

/** What would keep this schedule from doing anything. */
export function targetWarnings(
  s: Pick<MacroSchedule, "target" | "event">,
  { tabs, phones, queueLength }: { tabs: readonly TargetTab[]; phones: readonly TargetPhone[]; queueLength: number },
): string[] {
  const phoneEvent = s.event?.on === "connected" || s.event?.on === "crash";
  if (s.target.kind === "queue") {
    if (phoneEvent) return ["A phone event cannot start the queue. Choose a macro."];
    return queueLength === 0 ? ["The queue is empty."] : [];
  }
  const { tabId } = s.target;
  const tab = tabs.find((t) => t.id === tabId);
  if (!tab) return ["This macro was deleted. Choose another one."];
  if (tab.targetIds.length === 0) return ["No phones are ticked in this macro."];
  // A phone event comes from a phone that is there; until then being offline is normal.
  if (!phoneEvent && !phones.some((phone) => phone.status === "online" && tab.targetIds.includes(phone.id))) return ["None of its ticked phones is online."];
  return [];
}

/* ------------------------------ filters ------------------------------ */

export const SCHEDULE_FILTERS = [
  { id: "all", label: "All" },
  { id: "active", label: "Active" },
  { id: "time", label: "Time" },
  { id: "events", label: "Events" },
  { id: "webhooks", label: "Webhooks" },
] as const;
export type ScheduleFilter = (typeof SCHEDULE_FILTERS)[number]["id"];
/** With more schedules than this a search field shows. */
export const SEARCH_FROM = 6;

export function matchesFilter(s: MacroSchedule, filter: ScheduleFilter): boolean {
  switch (filter) {
    case "all":
      return true;
    case "active":
      return stateOf(s) === "active";
    case "time":
      return !s.event;
    case "events":
      return s.event !== undefined && s.event.on !== "webhook";
    case "webhooks":
      return s.event?.on === "webhook";
  }
}

export function searchText(s: MacroSchedule, name: string, when: { text: string; detail?: string }): string {
  return `${name} ${when.text} ${when.detail ?? ""} ${s.event?.package ?? ""}`.toLowerCase();
}

/** The schedules that start this macro. */
export function schedulesOf(schedules: readonly MacroSchedule[], tabId: string): MacroSchedule[] {
  return schedules.filter((s) => s.target.kind === "tab" && s.target.tabId === tabId);
}

/* ------------------------------ copies ------------------------------ */

/** A copy that is off and has not run. Its first time is still to come, so switching it on does not start it at once. */
export function copyOf(s: MacroSchedule, id: string, now: number): MacroSchedule {
  return { ...s, id, at: startAhead(s, now), enabled: false, lastRunAt: undefined, lastResult: undefined };
}

/** The first start of a schedule's rhythm that is not over yet. */
export function startAhead(s: MacroSchedule, now: number): number {
  if (s.kind === "event") return EVENT_AT;
  if (s.kind === "cron") return now;
  if (s.at > now) return s.at;
  const gap = s.kind === "every" ? s.everyMinutes * 60_000 : 24 * 3_600_000;
  return s.at + (Math.floor((now - s.at) / gap) + 1) * gap;
}

/* ------------------------------ the form ------------------------------ */

/** A time, or what it waits for. */
export type When = Exclude<MacroSchedule["kind"], "event"> | ScheduleEvent["on"];
export const isEventWhen = (when: When): when is ScheduleEvent["on"] => when === "connected" || when === "crash" || when === "webhook";
export const isPhoneEvent = (when: When) => when === "connected" || when === "crash";

/** What is in the form's fields: numbers stay text until they are right. */
export interface ScheduleDraft {
  /** `queue`, `tab:<id>`, or empty when nothing is chosen. */
  target: string;
  when: When;
  /** Value of a `datetime-local` field, in the browser's time. */
  at: string;
  every: string;
  cron: string;
  delay: string;
  cooldown: string;
  package: string;
}

/** Ready-made starts for the empty page. */
export type ScheduleStarter = "daily" | "hourly" | "crash";

export function toLocalInput(ms: number): string {
  const d = new Date(ms);
  return new Date(ms - d.getTimezoneOffset() * 60_000).toISOString().slice(0, 16);
}

export function blankDraft(now: number, target = "", starter?: ScheduleStarter): ScheduleDraft {
  return {
    target,
    when: starter === "crash" ? "crash" : "cron",
    at: toLocalInput(now + 5 * 60_000),
    every: "60",
    cron: starter === "hourly" ? "0 * * * *" : "0 8 * * *",
    delay: String(DEFAULT_DELAY_SECS),
    cooldown: String(DEFAULT_COOLDOWN_SECS),
    package: "",
  };
}

export function draftOf(s: MacroSchedule, now: number): ScheduleDraft {
  const blank = blankDraft(now);
  return {
    target: s.target.kind === "queue" ? "queue" : `tab:${s.target.tabId}`,
    when: s.event ? s.event.on : (s.kind as When),
    // Saving starts it over, so the time offered is the next one of the same rhythm, not one that is long over.
    at: s.kind === "every" || s.kind === "once" ? toLocalInput(startAhead(s, now)) : blank.at,
    every: String(s.everyMinutes),
    cron: s.cron ?? blank.cron,
    delay: String(s.event?.delaySecs ?? DEFAULT_DELAY_SECS),
    cooldown: String(s.event?.cooldownSecs ?? DEFAULT_COOLDOWN_SECS),
    package: s.event?.package ?? "",
  };
}

const whole = (text: string) => (/^\d+$/.test(text.trim()) ? Number(text) : NaN);
/** The shortest wait the form offers. The agent accepts less, so a schedule that already waits less may keep it. */
export const MIN_DELAY_SECS = 10;

export type DraftProblems = Partial<Record<"target" | "at" | "every" | "cron" | "delay" | "cooldown", string>>;

/** What has to be put right before the draft can be saved. `cronProblem` is the agent's answer, when there is one. */
export function problemsOf(
  draft: ScheduleDraft,
  { now, tabIds, savedDelay, cronProblem }: { now: number; tabIds: readonly string[]; savedDelay?: number; cronProblem?: string | null },
): DraftProblems {
  const out: DraftProblems = {};
  if (draft.target === "queue") {
    if (isPhoneEvent(draft.when)) out.target = "A phone event starts one macro on that phone, not the queue. Choose a saved macro.";
  } else if (!tabIds.some((id) => draft.target === `tab:${id}`)) out.target = draft.target ? "That macro was deleted. Choose another one." : "Choose a macro.";
  if (draft.when === "once" || draft.when === "every") {
    const at = new Date(draft.at).getTime();
    if (!Number.isFinite(at)) out.at = "Choose a date and a time.";
    // The field has no seconds: this minute still counts.
    else if (draft.when === "once" && at < now - 60_000) out.at = "That time is over. Choose a later one.";
  }
  if (draft.when === "every") {
    const every = whole(draft.every);
    if (!(every >= MIN_EVERY_MINUTES && every <= MAX_EVERY_MINUTES)) out.every = `A whole number from ${MIN_EVERY_MINUTES} to ${MAX_EVERY_MINUTES}.`;
  }
  if (draft.when === "cron") {
    const problem = cronProblem ?? cronError(draft.cron);
    if (problem) out.cron = problem;
  }
  if (isPhoneEvent(draft.when)) {
    const delay = whole(draft.delay);
    const least = Math.min(MIN_DELAY_SECS, savedDelay ?? MIN_DELAY_SECS);
    if (!(delay >= least && delay <= MAX_DELAY_SECS)) out.delay = `From ${least} to ${MAX_DELAY_SECS} seconds (10 minutes).`;
  }
  if (isEventWhen(draft.when)) {
    const cooldown = whole(draft.cooldown);
    if (!(cooldown >= MIN_COOLDOWN_SECS && cooldown <= MAX_COOLDOWN_SECS)) out.cooldown = `From ${MIN_COOLDOWN_SECS} to ${MAX_COOLDOWN_SECS} seconds (24 hours).`;
  }
  return out;
}

/** The saved form of a draft without problems. An event's date is the far-future one older ADBoards wait for. */
export function fieldsOf(draft: ScheduleDraft, now: number): Omit<MacroSchedule, "id" | "enabled"> {
  const { when } = draft;
  const event: ScheduleEvent | null = isEventWhen(when)
    ? {
        on: when,
        ...(isPhoneEvent(when) ? { delaySecs: whole(draft.delay) } : {}),
        cooldownSecs: whole(draft.cooldown),
        ...(when === "crash" && draft.package.trim() ? { package: draft.package.trim() } : {}),
      }
    : null;
  return {
    target: draft.target === "queue" ? { kind: "queue" } : { kind: "tab", tabId: draft.target.slice(4) },
    kind: isEventWhen(when) ? "event" : when,
    at: event ? EVENT_AT : when === "cron" ? now : new Date(draft.at).getTime(),
    everyMinutes: Number.isFinite(whole(draft.every)) ? Math.min(MAX_EVERY_MINUTES, Math.max(MIN_EVERY_MINUTES, whole(draft.every))) : 60,
    ...(when === "cron" ? { cron: draft.cron.trim() } : {}),
    ...(event ? { event } : {}),
  };
}

/** Buttons that fill in a cron expression. */
export const CRON_CHIPS: Array<{ label: string; cron: string }> = [
  { label: "Every 15 min", cron: "*/15 * * * *" },
  { label: "Hourly", cron: "0 * * * *" },
  { label: "Daily 08:00", cron: "0 8 * * *" },
  { label: "Weekdays 08:00", cron: "0 8 * * 1-5" },
  { label: "Weekly", cron: "0 9 * * 1" },
  { label: "Weekends 10:00", cron: "0 10 * * 0,6" },
  { label: "Every 2 h, 08–20", cron: "0 8-20/2 * * *" },
  { label: "Monthly", cron: "0 0 1 * *" },
];

/** The same expression written another way (`@hourly`) counts as the chip too. */
export function chipFor(expression: string): string | null {
  const text = expression.trim().toLowerCase();
  const plain = (CRON_SHORTCUTS[text] ?? text).replace(/\s+/g, " ");
  return CRON_CHIPS.find((chip) => chip.cron === plain)?.cron ?? null;
}

/** When a schedule runs next. Cron times come from the agent's clock when it has answered. */
export function nextRunOf(s: MacroSchedule, now: number, hostNext: Readonly<Record<string, number | null>>): number | null {
  if (stateOf(s) !== "active" || s.event) return null;
  const expression = (s.cron ?? "").trim();
  if (s.kind === "cron" && expression in hostNext) return hostNext[expression];
  return nextRunAt(s, now);
}

/** How to call a webhook, key in a header. In the address it would end up in the logs of every proxy on the way. */
export function webhookCurl(address: string, key: string): string {
  return `curl -X POST -H "Authorization: Bearer ${key}" ${address}`;
}

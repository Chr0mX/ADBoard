"use client";

import { useEffect, useRef, useState, type ComponentType } from "react";
import { AlertTriangle, ArrowRight, CalendarPlus, Copy, KeyRound, Pencil, Search, Trash2, X } from "lucide-react";
import { ChoiceGroup } from "@/components/ui/choice-group";
import { Switch } from "@/components/ui/switch";
import { ConfirmDialog, EmptyState } from "@/components/adboard/desk/bits";
import { GhostButton } from "@/components/adboard/macros/fields";
import { ScheduleForm, dateText } from "@/components/adboard/macros/schedule-form";
import type { SheetProps } from "@/components/adboard/macros/side-drawer";
import { browserOffset, useHostClock, useNow } from "@/components/adboard/macros/use-host-clock";
import { WebhookPanel } from "@/components/adboard/macros/webhook-panel";
import { agentBaseUrl } from "@/lib/api/auth";
import type { Device } from "@/lib/devices/types";
import type { MacroSchedule } from "@/lib/macro/automation";
import { addSchedule, duplicateSchedule, patchSchedule, removeSchedule, useAutomation } from "@/lib/macro/automation-store";
import type { MacroTab } from "@/lib/macro/core";
import { hookIds, newHook, removeHook } from "@/lib/macro/hooks";
import { closeScheduleForm, openScheduleForm, showSchedulesOf, useSchedulesUi } from "@/lib/macro/macros-nav";
import {
  SCHEDULE_FILTERS,
  SEARCH_FROM,
  clockNote,
  countdown,
  describeWhen,
  lastRun,
  matchesFilter,
  nextRunOf,
  searchText,
  stateOf,
  targetName,
  targetWarnings,
  type ScheduleFilter,
  type ScheduleStarter,
} from "@/lib/macro/schedules-view";
import { useSyncStatus } from "@/lib/sync/agent-store";
import { cn } from "@/lib/utils";

const STARTERS: Array<{ id: ScheduleStarter; label: string }> = [
  { id: "daily", label: "Daily at 08:00" },
  { id: "hourly", label: "Every hour" },
  { id: "crash", label: "On app crash" },
];

type Webhook = { id: string; name: string; fresh: { address: string; key: string } | null; busy: boolean; error: string | null };

/** All schedules: what starts by itself, when next, how it went, and what stands in its way. */
export function SchedulesView({
  tabs,
  devices,
  Sheet,
  onOpenMacro,
  onQueue,
}: {
  tabs: MacroTab[];
  devices: Device[];
  /** The form opens in the app's own kind of sheet. */
  Sheet: ComponentType<SheetProps>;
  onOpenMacro: (tabId: string) => void;
  onQueue: () => void;
}) {
  const { schedules, queue } = useAutomation();
  const { form, onlyTab } = useSchedulesUi();
  const sync = useSyncStatus("macro-schedules");
  const now = useNow();
  const { hostNext, hostOffset } = useHostClock(schedules);
  const [filter, setFilter] = useState<ScheduleFilter>("all");
  const [query, setQuery] = useState("");
  const [deleting, setDeleting] = useState<string | null>(null);
  const [webhook, setWebhook] = useState<Webhook | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const newButton = useRef<HTMLButtonElement>(null);
  const events = agentBaseUrl() !== null;

  // Which schedules have a key (null: not known yet).
  const [keyed, setKeyed] = useState<string[] | null>(null);
  const webhooks = schedules.filter((s) => s.event?.on === "webhook").length;
  useEffect(() => {
    if (!webhooks) return;
    let live = true;
    hookIds().then(
      (ids) => live && setKeyed(ids),
      () => {},
    );
    return () => {
      live = false;
    };
  }, [webhooks]);

  /** Focus went back to the button that opened a sheet. When that is on another page or gone, it goes to New schedule. */
  const refocus = () =>
    window.setTimeout(() => {
      if (!document.activeElement || document.activeElement === document.body) newButton.current?.focus();
    }, 0);

  const giveKey = async (id: string, name: string) => {
    setWebhook({ id, name, fresh: null, busy: true, error: null });
    // The answer may come after the panel was closed: then the key is dropped, not kept.
    const settle = (part: Partial<Webhook>) => setWebhook((open) => (open?.id === id ? { ...open, busy: false, ...part } : open));
    try {
      const fresh = await newHook(id);
      setKeyed((ids) => [...new Set([...(ids ?? []), id])]);
      settle({ fresh });
    } catch (error) {
      settle({ error: error instanceof Error ? error.message : "ADBoard could not be reached." });
    }
  };
  /** The schedule is gone or waits for something else: without it the key starts nothing. */
  const dropKey = (id: string) => {
    setKeyed((ids) => ids?.filter((other) => other !== id) ?? null);
    removeHook(id).catch(() => {});
  };

  const editing = form?.mode === "edit" ? schedules.find((s) => s.id === form.id) : undefined;
  const closeForm = () => {
    closeScheduleForm();
    refocus();
  };
  const save = (fields: Omit<MacroSchedule, "id" | "enabled">) => {
    const name = targetName(fields.target, tabs);
    const wantsKey = fields.event?.on === "webhook";
    if (editing) {
      // New timing: the last run is forgotten, so the schedule starts over.
      patchSchedule(editing.id, { cron: undefined, event: undefined, ...fields, lastRunAt: undefined, lastResult: undefined });
      const hadKey = editing.event?.on === "webhook";
      if (hadKey && !wantsKey) dropKey(editing.id);
      if (wantsKey && !hadKey) void giveKey(editing.id, name);
    } else {
      const id = addSchedule(fields);
      if (wantsKey) void giveKey(id, name);
      // What was just added must be in the list.
      setFilter("all");
      setQuery("");
      showSchedulesOf(null);
    }
    closeForm();
  };

  const rows = schedules.map((s) => ({ s, name: targetName(s.target, tabs), when: describeWhen(s, dateText), next: nextRunOf(s, now, hostNext) }));
  // Two alike rows still need buttons that can be told apart.
  const labels = new Map<string, string>();
  const seen = new Map<string, number>();
  for (const { s, name, when } of rows) {
    const label = `${name}, ${when.text}`;
    const times = (seen.get(label) ?? 0) + 1;
    seen.set(label, times);
    labels.set(s.id, times === 1 ? label : `${label} (${times})`);
  }
  const text = query.trim().toLowerCase();
  const shown = rows.filter(
    ({ s, name, when }) => matchesFilter(s, filter) && (!text || searchText(s, name, when).includes(text)) && (!onlyTab || (s.target.kind === "tab" && s.target.tabId === onlyTab)),
  );
  const count = (state: string) => rows.filter(({ s }) => stateOf(s) === state).length;
  const finished = count("finished");
  const nearest = rows.filter((row) => row.next !== null).sort((a, b) => a.next! - b.next!)[0];
  const usesClock = schedules.some((s) => s.kind === "cron");
  const note = usesClock ? clockNote(hostOffset, browserOffset()) : null;
  const deletingRow = rows.find(({ s }) => s.id === deleting);

  return (
    <div className="flex min-w-0 max-w-4xl flex-col gap-3" data-macro-schedules>
      <div className="flex items-center justify-between gap-2">
        <h3 className="t-heading text-[var(--pc-ink)]">Schedules</h3>
        <button ref={newButton} type="button" onClick={() => openScheduleForm({ mode: "new" })} className="inline-flex min-h-11 items-center gap-1.5 rounded-xl bg-[var(--pc-accent-fill)] px-4 text-sm font-semibold text-white" data-schedule-new>
          <CalendarPlus className="size-4" aria-hidden /> New schedule
        </button>
      </div>

      {schedules.length === 0 ? (
        <EmptyState
          title="Nothing starts by itself yet"
          action={
            <span className="flex flex-wrap justify-center gap-2" data-schedule-starters>
              {STARTERS.filter((starter) => events || starter.id !== "crash").map((starter) => (
                <GhostButton key={starter.id} onClick={() => openScheduleForm({ mode: "new", starter: starter.id })} data-schedule-starter={starter.id}>
                  {starter.label}
                </GhostButton>
              ))}
            </span>
          }
        >
          {events ? "A schedule starts a macro or the queue at a time, or when something happens. It runs on ADBoard, even when no browser is open." : "A schedule starts a macro or the queue at a time. Without an ADBoard agent it runs only while this page is open."}
        </EmptyState>
      ) : (
        <>
          <dl className="grid grid-cols-[auto_auto_minmax(0,1fr)] gap-x-6 gap-y-2 rounded-2xl border border-[var(--pc-line)] bg-[var(--pc-panel)] px-4 py-3" data-schedule-summary>
            <div>
              <dt className="text-xs text-[var(--pc-muted)]">Active</dt>
              <dd className="text-xl font-semibold text-[var(--pc-ink)]" data-count="active">{count("active")}</dd>
            </div>
            <div>
              <dt className="text-xs text-[var(--pc-muted)]">Paused</dt>
              <dd className="text-xl font-semibold text-[var(--pc-ink)]" data-count="paused">{count("paused")}</dd>
            </div>
            <div className="min-w-0">
              <dt className="text-xs text-[var(--pc-muted)]">Next run</dt>
              <dd className="text-sm text-[var(--pc-ink)]" data-count="next">
                {nearest ? (
                  <>
                    <span className="block font-semibold">{countdown(nearest.next!, now)}</span>
                    <span className="block truncate text-xs text-[var(--pc-muted)]">
                      {dateText(nearest.next!)} · {nearest.name}
                    </span>
                  </>
                ) : (
                  "No time set"
                )}
              </dd>
            </div>
            {finished > 0 && <p className="col-span-3 text-xs text-[var(--pc-muted)]">{finished === 1 ? "1 one-time schedule has" : `${finished} one-time schedules have`} already run.</p>}
          </dl>
          {note && (
            <p className="rounded-xl bg-[var(--pc-warn-soft)] px-3 py-2 text-xs text-[var(--pc-ink)]" data-schedule-clock-note>
              {note}
            </p>
          )}

          <div className="flex flex-wrap items-center gap-2">
            <ChoiceGroup label="Show schedules" className="flex flex-wrap gap-1.5" data-schedule-filters="">
              {SCHEDULE_FILTERS.map(({ id, label }) => (
                <button key={id} type="button" role="radio" aria-checked={filter === id} onClick={() => setFilter(id)} className="pc-toggle pc-toggle-sm" data-schedule-filter={id}>
                  {label}
                </button>
              ))}
            </ChoiceGroup>
            {schedules.length >= SEARCH_FROM && (
              <label className="relative min-w-40 flex-1">
                <Search className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-[var(--pc-muted)]" aria-hidden />
                <input type="search" value={query} onChange={(event) => setQuery(event.target.value)} placeholder="Search schedules" aria-label="Search schedules" className="h-9 w-full rounded-xl border border-[var(--pc-line)] bg-[var(--pc-paper)] pr-2 pl-9 text-sm text-[var(--pc-ink)]" data-schedule-search />
              </label>
            )}
            {schedules.some((s) => s.target.kind === "queue") && (
              <GhostButton onClick={onQueue} data-schedule-manage-queue>
                Manage Queue <ArrowRight className="size-4" aria-hidden />
              </GhostButton>
            )}
          </div>
          {onlyTab && (
            <p className="flex flex-wrap items-center gap-2 text-sm text-[var(--pc-ink)]" data-schedule-only>
              Only schedules of “{targetName({ kind: "tab", tabId: onlyTab }, tabs)}”
              <GhostButton onClick={() => showSchedulesOf(null)}>
                <X className="size-4" aria-hidden /> Show all
              </GhostButton>
            </p>
          )}
        </>
      )}
      {(notice || sync.state === "conflict") && (
        <p role="status" className="rounded-xl bg-[var(--pc-accent-soft)] px-3 py-2 text-xs text-[var(--pc-ink)]" data-schedule-notice>
          {sync.state === "conflict" ? (sync.message ?? "Another browser changed the schedules too. Check them below.") : notice}
        </p>
      )}

      {schedules.length > 0 && shown.length === 0 && <p className="px-1 text-sm text-[var(--pc-muted)]">No schedule matches.</p>}
      <ul className="flex flex-col gap-2" data-schedule-list>
        {shown.map(({ s, name, when, next }) => (
          <ScheduleRow
            key={s.id}
            schedule={s}
            name={name}
            label={labels.get(s.id)!}
            when={when}
            next={next}
            now={now}
            queueLength={queue.length}
            warnings={[...targetWarnings(s, { tabs, phones: devices, queueLength: queue.length }), ...(s.event?.on === "webhook" && keyed && !keyed.includes(s.id) ? ["It has no key yet, so nobody can call it."] : [])]}
            onOpenTarget={s.target.kind === "queue" ? onQueue : tabs.some((t) => s.target.kind === "tab" && t.id === s.target.tabId) ? () => s.target.kind === "tab" && onOpenMacro(s.target.tabId) : null}
            onToggle={() => patchSchedule(s.id, { enabled: !s.enabled })}
            onEdit={() => openScheduleForm({ mode: "edit", id: s.id })}
            onDuplicate={() => {
              if (duplicateSchedule(s.id)) setNotice(`Copied “${name}”. The copy is paused, right below it.${s.event?.on === "webhook" ? " It has no key yet." : ""}`);
            }}
            onWebhook={() => setWebhook({ id: s.id, name, fresh: null, busy: false, error: null })}
            onDelete={() => setDeleting(s.id)}
          />
        ))}
      </ul>

      {form && (form.mode === "new" || editing) && (
        <Sheet title={editing ? "Edit schedule" : "New schedule"} onClose={closeForm} dataSheet="schedule-form">
          <ScheduleForm key={form.mode === "edit" ? form.id : `new:${form.target ?? ""}:${form.starter ?? ""}`} request={form} saved={editing} tabs={tabs} devices={devices} queueLength={queue.length} onSave={save} onCancel={closeForm} />
        </Sheet>
      )}
      {webhook && (
        <Sheet
          title="Webhook URL and key"
          onClose={() => {
            setWebhook(null);
            refocus();
          }}
          dataSheet="schedule-webhook"
        >
          <WebhookPanel
            scheduleId={webhook.id}
            name={webhook.name}
            hasKey={keyed ? keyed.includes(webhook.id) : null}
            fresh={webhook.fresh}
            busy={webhook.busy}
            error={webhook.error}
            onNewKey={() => void giveKey(webhook.id, webhook.name)}
            onClose={() => {
              setWebhook(null);
              refocus();
            }}
          />
        </Sheet>
      )}
      {deletingRow && (
        <ConfirmDialog
          title="Delete this schedule?"
          body={
            <>
              “{deletingRow.name}”, {deletingRow.when.text}. {deletingRow.s.target.kind === "queue" ? "The queue itself is kept." : "The macro itself is kept."}
              {deletingRow.s.event?.on === "webhook" ? " Its webhook URL stops working." : ""}
            </>
          }
          confirmLabel="Delete schedule"
          onCancel={() => setDeleting(null)}
          onConfirm={() => {
            if (deletingRow.s.event?.on === "webhook") dropKey(deletingRow.s.id);
            removeSchedule(deletingRow.s.id);
            setNotice(null);
            setDeleting(null);
            refocus();
          }}
        />
      )}
    </div>
  );
}

const LAST_TONE = { started: "text-[var(--pc-signal)]", skipped: "text-[var(--pc-warn)]", other: "text-[var(--pc-muted)]" } as const;
const LAST_WORD = { started: "Started", skipped: "Skipped", other: "Last run" } as const;

function ScheduleRow({
  schedule: s,
  name,
  label,
  when,
  next,
  now,
  queueLength,
  warnings,
  onOpenTarget,
  onToggle,
  onEdit,
  onDuplicate,
  onWebhook,
  onDelete,
}: {
  schedule: MacroSchedule;
  name: string;
  /** Name and timing, different for every row: what its buttons are for. */
  label: string;
  when: { text: string; detail?: string };
  next: number | null;
  now: number;
  queueLength: number;
  warnings: string[];
  onOpenTarget: (() => void) | null;
  onToggle: () => void;
  onEdit: () => void;
  onDuplicate: () => void;
  onWebhook: () => void;
  onDelete: () => void;
}) {
  const state = stateOf(s);
  const last = lastRun(s.lastResult);
  const isQueue = s.target.kind === "queue";
  const nextText =
    state === "paused"
      ? "Paused"
      : state === "finished"
        ? "Already run"
        : s.event
          ? s.event.on === "webhook"
            ? "Triggered by POST"
            : "Waiting for event"
          : next === null
            ? "Never: there is no such date"
            : `Next ${countdown(next, now)}`;
  return (
    <li className={cn("flex min-w-0 flex-col gap-2 rounded-2xl border bg-[var(--pc-panel)] p-3", warnings.length ? "border-[var(--pc-warn)]" : "border-[var(--pc-line)]")} data-schedule-item={name} data-state={state}>
      <div className="flex flex-wrap items-start gap-x-3 gap-y-2 md:flex-nowrap">
        <label className="flex min-h-11 shrink-0 items-center">
          <Switch checked={s.enabled} onChange={onToggle} aria-label={`Turn on: ${label}`} />
        </label>
        <div className="min-w-0 flex-1 basis-0">
          {onOpenTarget ? (
            <button type="button" onClick={onOpenTarget} aria-label={`Open ${label}`} className="block max-w-full truncate text-left text-sm font-semibold text-[var(--pc-ink)] underline-offset-2 hover:underline" data-schedule-open-target>
              {name}
              {isQueue ? ` (${queueLength})` : ""}
            </button>
          ) : (
            <span className="text-sm font-semibold text-[var(--pc-warn)]">{name}</span>
          )}
          <p className="flex flex-wrap items-center gap-x-2 gap-y-1 text-sm text-[var(--pc-ink)]">
            <span data-schedule-when-text>{when.text}</span>
            {when.detail && <span className={cn("rounded-md border border-[var(--pc-line)] px-1.5 text-meta text-[var(--pc-muted)]", s.kind === "cron" && "font-mono")}>{when.detail}</span>}
          </p>
          <p className="text-xs text-[var(--pc-muted)]" data-schedule-next>
            {nextText}
            {next !== null && state === "active" ? `, ${dateText(next)}` : ""}
          </p>
          {last && (
            <p className="text-xs text-[var(--pc-muted)]" data-schedule-last={last.state}>
              <span className={cn("font-semibold", LAST_TONE[last.state])}>{LAST_WORD[last.state]}</span>
              {s.lastRunAt ? ` ${dateText(s.lastRunAt)}` : ""}
              {last.state === "started" ? "" : `: ${last.text}`}
            </p>
          )}
        </div>
        <div className="flex w-full flex-wrap gap-1.5 md:w-auto">
          <GhostButton onClick={onEdit} aria-label={`Edit: ${label}`} data-schedule-edit>
            <Pencil className="size-4" aria-hidden /> Edit
          </GhostButton>
          <GhostButton onClick={onDuplicate} aria-label={`Duplicate: ${label}`} data-schedule-duplicate>
            <Copy className="size-4" aria-hidden /> Duplicate
          </GhostButton>
          {s.event?.on === "webhook" && (
            <GhostButton onClick={onWebhook} aria-label={`URL and key: ${label}`} data-schedule-webhook>
              <KeyRound className="size-4" aria-hidden /> URL and key
            </GhostButton>
          )}
          <GhostButton onClick={onDelete} aria-label={`Delete: ${label}`} data-schedule-delete>
            <Trash2 className="size-4" aria-hidden /> Delete
          </GhostButton>
        </div>
      </div>
      {warnings.map((warning) => (
        <p key={warning} className="flex items-center gap-1.5 rounded-lg bg-[var(--pc-warn-soft)] px-2 py-1.5 text-xs text-[var(--pc-ink)]" data-schedule-warning>
          <AlertTriangle className="size-4 shrink-0 text-[var(--pc-warn)]" aria-hidden /> {warning}
        </p>
      ))}
    </li>
  );
}

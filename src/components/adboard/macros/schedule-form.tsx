"use client";

import { useId, useRef, useState, type ReactNode } from "react";
import { ChoiceGroup } from "@/components/ui/choice-group";
import { browserOffset, useCronPreview, useNow } from "@/components/adboard/macros/use-host-clock";
import { agentBaseUrl } from "@/lib/api/auth";
import type { MacroSchedule } from "@/lib/macro/automation";
import type { MacroTab } from "@/lib/macro/core";
import type { ScheduleForm as FormRequest } from "@/lib/macro/macros-nav";
import {
  CRON_CHIPS,
  blankDraft,
  chipFor,
  clockNote,
  describeCron,
  draftOf,
  fieldsOf,
  isEventWhen,
  isPhoneEvent,
  problemsOf,
  targetWarnings,
  type ScheduleDraft,
  type When,
} from "@/lib/macro/schedules-view";
import type { Device } from "@/lib/devices/types";
import { cn } from "@/lib/utils";

const TIMES: Array<{ id: When; label: string }> = [
  { id: "once", label: "Once" },
  { id: "every", label: "Every N min" },
  { id: "cron", label: "Cron expression" },
];
const EVENTS: Array<{ id: When; label: string }> = [
  { id: "connected", label: "Phone connects" },
  { id: "crash", label: "App crashes" },
  { id: "webhook", label: "Webhook URL" },
];

export const dateText = (ms: number) => new Date(ms).toLocaleString([], { weekday: "short", day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });

const inputClass = "h-11 w-full min-w-0 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)] px-3 text-sm text-[var(--pc-ink)] aria-[invalid=true]:border-[var(--pc-warn)]";

/** A field with its hint and, when something is wrong, what: both are read out with it. */
function Field({ label, hint, problem, className, children }: { label: string; hint?: ReactNode; problem?: string; className?: string; children: (props: { id: string; "aria-describedby"?: string; "aria-invalid"?: true; className: string }) => ReactNode }) {
  const id = useId();
  const described = [hint ? `${id}-hint` : "", problem ? `${id}-problem` : ""].filter(Boolean).join(" ") || undefined;
  return (
    <div className={cn("flex min-w-0 flex-col gap-1", className)}>
      <label htmlFor={id} className="text-sm font-medium text-[var(--pc-ink)]">
        {label}
      </label>
      {children({ id, "aria-describedby": described, "aria-invalid": problem ? true : undefined, className: inputClass })}
      {problem && (
        <p id={`${id}-problem`} className="text-xs text-[var(--pc-warn)]" data-schedule-problem>
          {problem}
        </p>
      )}
      {hint && (
        <p id={`${id}-hint`} className="text-xs text-[var(--pc-muted)]">
          {hint}
        </p>
      )}
    </div>
  );
}

const Note = ({ children, warn = false }: { children: ReactNode; warn?: boolean }) => (
  <p className={cn("rounded-lg px-3 py-2 text-xs text-[var(--pc-ink)]", warn ? "bg-[var(--pc-warn-soft)]" : "bg-[var(--pc-accent-soft)]")}>{children}</p>
);

export function ScheduleForm({
  request,
  saved,
  tabs,
  devices,
  queueLength,
  onSave,
  onCancel,
}: {
  request: FormRequest;
  /** The schedule being edited. */
  saved?: MacroSchedule;
  tabs: MacroTab[];
  devices: Device[];
  queueLength: number;
  onSave: (fields: Omit<MacroSchedule, "id" | "enabled">) => void;
  onCancel: () => void;
}) {
  const now = useNow();
  const form = useRef<HTMLFormElement>(null);
  const [draft, setDraft] = useState<ScheduleDraft>(() =>
    saved ? draftOf(saved, Date.now()) : blankDraft(Date.now(), request.mode === "new" ? (request.target ?? "") : "", request.mode === "new" ? request.starter : undefined),
  );
  const [tried, setTried] = useState(false);
  const change = (part: Partial<ScheduleDraft>) => setDraft((d) => ({ ...d, ...part }));
  const { when } = draft;
  const phoneEvent = isPhoneEvent(when);
  // Events are the agent's: without one nothing would see them.
  const events = agentBaseUrl() !== null;

  const expression = draft.cron.trim();
  const preview = useCronPreview(expression, when === "cron");
  const problems = problemsOf(draft, { now, tabIds: tabs.map((t) => t.id), savedDelay: saved?.event?.delaySecs, cronProblem: preview?.error });
  // An empty choice is only wrong once saving was tried; a wrong one is said at once.
  const said = tried ? problems : { ...problems, target: draft.target ? problems.target : undefined };

  const queue = draft.target === "queue";
  const tab = tabs.find((t) => draft.target === `tab:${t.id}`);
  const warnings = queue || tab ? targetWarnings({ target: queue ? { kind: "queue" } : { kind: "tab", tabId: tab!.id }, event: isEventWhen(when) ? { on: when } : undefined }, { tabs, phones: devices, queueLength }) : [];
  const startIsOver = when === "every" && !problems.at && new Date(draft.at).getTime() < now;
  const mismatch = when === "cron" && preview ? clockNote(preview.offset, browserOffset()) : null;

  const triggers = (label: string, options: typeof TIMES) => (
    <div className="flex flex-col gap-1.5">
      <span className="text-xs text-[var(--pc-muted)]">{label}</span>
      <div className="grid grid-cols-3 gap-1.5">
        {options.map((option) => (
          <button key={option.id} type="button" role="radio" aria-checked={when === option.id} onClick={() => change({ when: option.id })} className="pc-toggle pc-toggle-md whitespace-normal px-1 text-center" data-schedule-when={option.id}>
            {option.label}
          </button>
        ))}
      </div>
    </div>
  );

  return (
    <form
      ref={form}
      noValidate
      className="flex min-h-0 flex-1 flex-col gap-5"
      data-schedule-form={saved ? "edit" : "new"}
      onSubmit={(event) => {
        event.preventDefault();
        setTried(true);
        if (Object.keys(problems).length > 0) {
          window.setTimeout(() => form.current?.querySelector<HTMLElement>('[aria-invalid="true"]')?.focus(), 0);
          return;
        }
        onSave(fieldsOf(draft, Date.now()));
      }}
    >
      <section className="flex flex-col gap-3" aria-label="What to run">
        <h3 className="t-heading text-[var(--pc-ink)]">What to run</h3>
        <ChoiceGroup label="What to run" className="grid grid-cols-2 gap-1.5">
          <button type="button" role="radio" aria-checked={!queue} onClick={() => queue && change({ target: "" })} className="pc-toggle pc-toggle-md" data-schedule-kind="tab">
            A saved macro
          </button>
          <button type="button" role="radio" aria-checked={queue} disabled={phoneEvent && !queue} onClick={() => change({ target: "queue" })} className="pc-toggle pc-toggle-md" data-schedule-kind="queue">
            Macro Queue ({queueLength})
          </button>
        </ChoiceGroup>
        {!queue && (
          <Field label="Macro" problem={said.target}>
            {(props) => (
              <select {...props} value={tab ? draft.target : ""} onChange={(event) => change({ target: event.target.value })} data-schedule-target>
                <option value="" disabled>
                  {tabs.length ? "Choose a macro" : "There are no macros yet"}
                </option>
                {tabs.map((t) => (
                  <option key={t.id} value={`tab:${t.id}`}>
                    {t.name} ({t.targetIds.length} phone{t.targetIds.length === 1 ? "" : "s"} ticked)
                  </option>
                ))}
              </select>
            )}
          </Field>
        )}
        {queue && said.target && <Note warn>{said.target}</Note>}
        {!said.target && warnings.map((text) => <Note key={text} warn>{text}{tab && tab.targetIds.length === 0 ? " Tick them in its Run section, or nothing starts." : ""}</Note>)}
        {phoneEvent && !queue && <p className="text-xs text-[var(--pc-muted)]">Phone events start one macro, so the queue cannot be chosen here.</p>}
      </section>

      <section className="flex flex-col gap-3" aria-label="When to run">
        <h3 className="t-heading text-[var(--pc-ink)]">When to run</h3>
        <ChoiceGroup label="When to run" className="flex flex-col gap-3">
          {triggers("At a time", TIMES)}
          {events && triggers("When something happens", EVENTS)}
        </ChoiceGroup>
        {saved?.event?.on === "webhook" && when !== "webhook" && <Note warn>Saving ends this schedule&apos;s webhook URL: its key stops working.</Note>}

        {when === "cron" && (
          <>
            <div className="flex flex-wrap gap-1.5" role="group" aria-label="Ready-made times">
              {CRON_CHIPS.map((chip) => (
                <button key={chip.cron} type="button" aria-pressed={chipFor(expression) === chip.cron} onClick={() => change({ cron: chip.cron })} className="pc-toggle pc-toggle-sm" data-schedule-chip={chip.cron}>
                  {chip.label}
                </button>
              ))}
            </div>
            <Field label="Cron expression" problem={said.cron} hint="Minute, hour, day of month, month, day of week. For example 5 20 * * * is every day at 20:05.">
              {(props) => <input {...props} className={cn(props.className, "font-mono")} value={draft.cron} onChange={(event) => change({ cron: event.target.value })} spellCheck={false} autoCapitalize="off" autoComplete="off" data-schedule-cron />}
            </Field>
            <div aria-live="polite" className="flex flex-col gap-2 text-xs" data-schedule-preview>
              {!problems.cron && preview && (
                <div className="flex flex-col gap-1 rounded-lg border border-[var(--pc-line)] px-3 py-2">
                  <span className="font-medium text-[var(--pc-ink)]">{describeCron(expression) ?? "Next runs"}</span>
                  {preview.next.length ? (
                    <ol className="flex flex-col gap-0.5 text-[var(--pc-muted)]">
                      {preview.next.map((at) => (
                        <li key={at}>{dateText(at)}</li>
                      ))}
                    </ol>
                  ) : (
                    <span className="text-[var(--pc-warn)]">Never: there is no such date.</span>
                  )}
                </div>
              )}
              {mismatch && (
                <div data-schedule-clock-note>
                  <Note warn>{mismatch}</Note>
                </div>
              )}
            </div>
            <p className="text-xs text-[var(--pc-muted)]">A cron time missed by more than 5 minutes, because ADBoard was off, is skipped.</p>
          </>
        )}

        {(when === "once" || when === "every") && (
          <div className="grid gap-3 sm:grid-cols-2">
            <Field label={when === "once" ? "Date and time" : "Starting"} problem={said.at}>
              {(props) => <input {...props} type="datetime-local" value={draft.at} onChange={(event) => change({ at: event.target.value })} data-schedule-at />}
            </Field>
            {when === "every" && (
              <Field label="Minutes between runs" problem={said.every} hint="1 to 1440 (24 hours)">
                {(props) => <input {...props} type="number" inputMode="numeric" min={1} max={1440} value={draft.every} onChange={(event) => change({ every: event.target.value })} data-schedule-every />}
              </Field>
            )}
          </div>
        )}
        {startIsOver && <Note>That start is already over, so it runs once right after saving and then keeps to the rhythm.</Note>}
        {(when === "once" || when === "every") && <p className="text-xs text-[var(--pc-muted)]">A run missed because ADBoard was off happens once, when ADBoard is back.</p>}

        {isEventWhen(when) && (
          <div className="grid gap-3 sm:grid-cols-2">
            {phoneEvent && (
              <Field label="Wait first (seconds)" problem={said.delay} hint="The phone has to stay connected this long. 10 to 600.">
                {(props) => <input {...props} type="number" inputMode="numeric" min={0} max={600} value={draft.delay} onChange={(event) => change({ delay: event.target.value })} data-schedule-delay />}
              </Field>
            )}
            <Field label="Not again for (seconds)" problem={said.cooldown} hint={phoneEvent ? "Counted for each phone. At least 10." : "Calls that come sooner start nothing. At least 10."}>
              {(props) => <input {...props} type="number" inputMode="numeric" min={10} max={86400} value={draft.cooldown} onChange={(event) => change({ cooldown: event.target.value })} data-schedule-cooldown />}
            </Field>
            {when === "crash" && (
              <Field label="Only this app (optional)" hint="Its package name. Empty means any app." className="sm:col-span-2">
                {(props) => <input {...props} className={cn(props.className, "font-mono")} value={draft.package} maxLength={200} spellCheck={false} autoCapitalize="off" autoComplete="off" placeholder="com.example.game" onChange={(event) => change({ package: event.target.value })} data-schedule-package />}
              </Field>
            )}
          </div>
        )}
        {phoneEvent && <Note>Plays only on the phone it happened to, and only if that phone is ticked in the macro.</Note>}
        {when === "webhook" && (
          <Note>
            Another program starts it by sending a POST request to <code className="font-mono break-all">/hooks/macro/{saved?.id ?? "{id}"}</code> with its key.{" "}
            {saved?.event?.on === "webhook" ? "The key stays the same when you save." : "The key is shown once, right after you save."}
          </Note>
        )}
      </section>

      <div className="sticky bottom-0 -mx-1 mt-auto shadow-[0_2rem_0_0_var(--pc-paper)] flex flex-col gap-2 border-t border-[var(--pc-line)] bg-[var(--pc-paper)] px-1 py-3">
        {saved && <p className="text-xs text-[var(--pc-muted)]">Saving changes this schedule and starts it over: its last run is forgotten.</p>}
        <div className="flex justify-end gap-2">
          <button type="button" onClick={onCancel} className="h-11 min-h-11 rounded-xl border border-[var(--pc-line)] px-4 text-sm text-[var(--pc-ink)]" data-schedule-cancel>
            Cancel
          </button>
          <button type="submit" className="h-11 min-h-11 rounded-xl bg-[var(--pc-accent-fill)] px-4 text-sm font-semibold text-white" data-schedule-save>
            {saved ? "Save changes" : "Add schedule"}
          </button>
        </div>
      </div>
    </form>
  );
}

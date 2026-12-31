"use client";

import { CalendarClock, CalendarPlus, ListOrdered, Smartphone, Workflow } from "lucide-react";
import { useStoredString } from "@/hooks/use-stored-flag";
import { ChoiceGroup } from "@/components/ui/choice-group";
import { GhostButton } from "@/components/adboard/macros/fields";
import { useHostClock, useNow } from "@/components/adboard/macros/use-host-clock";
import { useAgentSessionInfo } from "@/components/adboard/sign-in-gate";
import { useAutomation } from "@/lib/macro/automation-store";
import type { MacroTab } from "@/lib/macro/core";
import { openScheduleForm, showSchedulesOf } from "@/lib/macro/macros-nav";
import { countdown, macroViewFrom, nextRunOf, schedulesOf, visibleMacroViews, type MacroView } from "@/lib/macro/schedules-view";
import { appKey } from "@/lib/ui/app-key";

const ICONS: Record<MacroView, typeof Workflow> = { macros: Workflow, queue: ListOrdered, schedules: CalendarClock, phones: Smartphone };

/** The open page of Macros. The phone app remembers its own, so the two never move each other. */
export function useMacroView() {
  const { isGlobalAdmin } = useAgentSessionInfo();
  const [stored, setStored] = useStoredString(appKey("adboard-macros-tab"));
  return [macroViewFrom(stored, isGlobalAdmin), setStored as (view: MacroView) => void] as const;
}

/** Macros, Queue, Schedules and Phones, all in sight at once: four equal columns, never a row to swipe. */
export function MacroViewBar({ view, onView, isGlobalAdmin }: { view: MacroView; onView: (view: MacroView) => void; isGlobalAdmin: boolean }) {
  const views = visibleMacroViews(isGlobalAdmin);
  // One page is no choice.
  if (views.length < 2) return null;
  return (
    <ChoiceGroup kind="tabs" label="Pages of Macros" className="pc-segmented grid shrink-0 grid-cols-4 sm:max-w-2xl" data-macro-views="">
      {views.map(({ id, label }) => {
        const Icon = ICONS[id];
        return (
          <button
            key={id}
            type="button"
            role="tab"
            aria-selected={view === id}
            data-macro-view={id}
            onClick={() => onView(id)}
            className="pc-segment min-w-0 flex-col gap-0.5 py-1 sm:flex-row"
          >
            <Icon className="size-4 shrink-0" aria-hidden />
            <span className="max-w-full truncate">{label}</span>
          </button>
        );
      })}
    </ChoiceGroup>
  );
}

/** Opens Schedules from a macro: its own schedules, or the form with this macro chosen. */
export function useMacroSchedules(tab: MacroTab) {
  const [, setView] = useMacroView();
  const { schedules } = useAutomation();
  return {
    count: schedulesOf(schedules, tab.id).length,
    show: () => {
      showSchedulesOf(tab.id);
      setView("schedules");
    },
    add: () => {
      showSchedulesOf(null);
      openScheduleForm({ mode: "new", target: `tab:${tab.id}` });
      setView("schedules");
    },
  };
}

/** Under a macro's Run card: what starts it by itself. */
export function MacroScheduleShortcut({ tab }: { tab: MacroTab }) {
  const { count, show, add } = useMacroSchedules(tab);
  return (
    <div className="flex flex-wrap items-center gap-2" data-macro-schedule-shortcut={tab.name}>
      {count > 0 && (
        <GhostButton onClick={show} data-macro-schedules-open>
          <CalendarClock className="size-4" aria-hidden /> Schedules ({count})
        </GhostButton>
      )}
      <GhostButton onClick={add} data-macro-schedule-this>
        <CalendarPlus className="size-4" aria-hidden /> Schedule this macro
      </GhostButton>
    </div>
  );
}

/** In the Macro panel beside the phone: when this macro starts by itself next. Read-only; opens Schedules. */
export function NextRunPill({ tab, onOpen }: { tab: MacroTab; onOpen: () => void }) {
  const { isGlobalAdmin } = useAgentSessionInfo();
  return isGlobalAdmin ? <NextRun tab={tab} onOpen={onOpen} /> : null;
}

function NextRun({ tab, onOpen }: { tab: MacroTab; onOpen: () => void }) {
  const { count, show } = useMacroSchedules(tab);
  const { schedules } = useAutomation();
  const own = schedulesOf(schedules, tab.id);
  const { hostNext } = useHostClock(own);
  const now = useNow();
  if (count === 0) return null;
  const times = own.map((s) => nextRunOf(s, now, hostNext)).filter((t): t is number => t !== null);
  const next = times.length ? Math.min(...times) : null;
  return (
    <button
      type="button"
      onClick={() => {
        show();
        onOpen();
      }}
      className="pc-toggle pc-toggle-sm inline-flex items-center gap-1.5 self-start pointer-coarse:min-h-11"
      data-macro-dock-next-run
    >
      <CalendarClock className="size-4" aria-hidden />
      {next === null ? `Schedules (${count})` : `Next scheduled run ${countdown(next, now)}`}
    </button>
  );
}

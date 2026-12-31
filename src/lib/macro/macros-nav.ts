"use client";

import { useSyncExternalStore } from "react";
import type { ScheduleStarter } from "@/lib/macro/schedules-view";

/*
 * Which schedule form is open, and which macro the list is narrowed to. Outside React state because the button that asks
 * for it ("+ Schedule this macro", the Macro panel in Control) sits on another page than the form. In memory only.
 */

export type ScheduleForm = { mode: "new"; target?: string; starter?: ScheduleStarter } | { mode: "edit"; id: string };

interface SchedulesUi {
  form: ScheduleForm | null;
  /** Show only the schedules of this macro. */
  onlyTab: string | null;
}

const EMPTY: SchedulesUi = { form: null, onlyTab: null };
let state = EMPTY;
const listeners = new Set<() => void>();
function set(next: Partial<SchedulesUi>) {
  state = { ...state, ...next };
  listeners.forEach((listener) => listener());
}

export const openScheduleForm = (form: ScheduleForm) => set({ form });
export const closeScheduleForm = () => set({ form: null });
export const showSchedulesOf = (tabId: string | null) => set({ onlyTab: tabId });

export function useSchedulesUi() {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    () => state,
    () => EMPTY,
  );
}

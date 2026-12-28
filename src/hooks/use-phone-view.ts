"use client";

import { useMemo, useState } from "react";
import { useStoredString } from "@/hooks/use-stored-flag";
import { useLibrary } from "@/lib/desk/store";
import {
  filterCount,
  parseView,
  serializeView,
  shownPhones,
  usableView,
  viewChoices,
  withoutFilters,
  type PhoneView,
  type ViewChoices,
} from "@/lib/devices/phone-view";
import type { Device } from "@/lib/devices/types";
import { appKey } from "@/lib/ui/app-key";

export const PHONE_VIEW_KEY = "adboard-phone-view";
/** The group filter from before the other filters: still read, never written. */
const OLD_GROUP_KEY = "adboard-group-filter";

export interface PhoneViewState {
  view: PhoneView;
  choices: ViewChoices;
  /** The phones to show, filtered and sorted. */
  shown: Device[];
  total: number;
  search: string;
  /** Something hides phones: a filter or a search. */
  narrowed: boolean;
  filters: number;
  setSearch: (text: string) => void;
  change: (patch: Partial<PhoneView>) => void;
  showAll: () => void;
}

/**
 * What the phone list and the grid show. Both read the same choice, so a list narrowed to one group is the same phones
 * in the grid. The search is not kept: it is gone with the page.
 */
export function usePhoneView(devices: Device[]): PhoneViewState {
  const [stored, setStored] = useStoredString(appKey(PHONE_VIEW_KEY));
  const [oldGroup] = useStoredString(OLD_GROUP_KEY);
  const [search, setSearch] = useState("");
  const { tags } = useLibrary();
  const choices = useMemo(() => viewChoices(devices, tags), [devices, tags]);
  const view = useMemo(() => {
    const saved = parseView(stored);
    return usableView(stored === null && oldGroup ? { ...saved, group: oldGroup } : saved, choices);
  }, [stored, oldGroup, choices]);
  const shown = useMemo(() => shownPhones(devices, view, search, tags), [devices, view, search, tags]);
  // "{}" and not nothing: nothing would bring the old group filter back.
  const save = (next: PhoneView) => setStored(serializeView(next) ?? "{}");
  const filters = filterCount(view);
  return {
    view,
    choices,
    shown,
    total: devices.length,
    search,
    narrowed: filters > 0 || search.trim() !== "",
    filters,
    setSearch,
    change: (patch) => save({ ...view, ...patch }),
    showAll: () => {
      setSearch("");
      save(withoutFilters(view));
    },
  };
}

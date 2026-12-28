"use client";

import { SlidersHorizontal } from "lucide-react";
import { useId, useMemo, useState } from "react";
import { ScrollArea } from "@/components/ui/scroll-area";
import { DeviceCard } from "@/components/adboard/device-card";
import { PhoneSearch, PhoneViewFields, PhonesShown } from "@/components/adboard/phone-view-controls";
import type { SelectionEvent } from "@/hooks/use-adboard";
import { usePhoneView } from "@/hooks/use-phone-view";
import { phoneSections } from "@/lib/devices/phone-view";
import type { Device } from "@/lib/devices/types";
import { cn } from "@/lib/utils";

interface DeviceGridProps {
  devices: Device[];
  activeId: string | null;
  selectedIds: Set<string>;
  onSelect: (event: SelectionEvent) => void;
  onToggleSelected: (deviceId: string, selected: boolean) => void;
  /** The container already titles the list "Devices": only the headings of its sections show. */
  hostsHeadingOnly?: boolean;
  /** Desktop panel: flat one-column rows (see DeviceCard). */
  dense?: boolean;
}

export function DeviceGrid({ devices, activeId, selectedIds, onSelect, onToggleSelected, hostsHeadingOnly = false, dense = false }: DeviceGridProps) {
  const state = usePhoneView(devices);
  const { shown, view } = state;
  const sections = useMemo(() => phoneSections(shown, view.groupBy), [shown, view.groupBy]);
  const [open, setOpen] = useState(false);
  const fieldsId = useId();
  const headings = sections.some((section) => section.label);

  return (
    <section className="flex min-h-0 flex-1 flex-col gap-3">
      {!hostsHeadingOnly && <h2 className="t-heading text-[var(--pc-ink)]">Devices</h2>}
      {devices.length > 1 && (
        <div className="flex flex-col gap-2" data-phone-view-bar>
          <div className="flex items-center gap-2">
            <PhoneSearch state={state} className="flex-1" />
            <button
              type="button"
              aria-expanded={open}
              aria-controls={open ? fieldsId : undefined}
              aria-label={state.filters > 0 ? `Filter and sort, ${state.filters} on` : "Filter and sort"}
              title="Filter, sort and group"
              onClick={() => setOpen(!open)}
              className={cn("pc-toggle pc-toggle-sm shrink-0 pointer-coarse:h-11 pointer-coarse:min-w-11", state.filters === 0 && "pc-toggle-icon")}
              data-phone-view-open
            >
              <SlidersHorizontal className="size-3.5" aria-hidden />
              {state.filters > 0 && <span>{state.filters}</span>}
            </button>
          </div>
          {open && (
            <div id={fieldsId}>
              <PhoneViewFields state={state} />
            </div>
          )}
          <PhonesShown state={state}>The others still follow All, and Multi if ticked.</PhonesShown>
        </div>
      )}
      <ScrollArea className="min-h-0 flex-1">
        <div className="flex flex-col gap-4 pr-2">
          {sections.map((section) => (
            <div key={section.key} className="flex flex-col gap-2" data-phone-section={section.key}>
              {headings && (
                <div className="flex items-baseline justify-between gap-2">
                  <h3 className="min-w-0 truncate text-meta text-[var(--pc-muted)]">{section.label}</h3>
                  <span className="text-meta text-[var(--pc-muted)]" title="Online / all">
                    {section.phones.filter((d) => d.status === "online").length}/{section.phones.length}
                  </span>
                </div>
              )}
              <div className={dense ? "flex flex-col gap-0.5" : "grid grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-1 xl:grid-cols-2"}>
                {section.phones.map((device) => (
                  <DeviceCard
                    key={device.id}
                    device={device}
                    isActive={device.id === activeId}
                    isSelected={selectedIds.has(device.id)}
                    onSelect={onSelect}
                    onToggleSelected={onToggleSelected}
                    dense={dense}
                  />
                ))}
              </div>
            </div>
          ))}
        </div>
      </ScrollArea>
    </section>
  );
}

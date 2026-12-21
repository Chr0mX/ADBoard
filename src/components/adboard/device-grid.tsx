"use client";

import { ScrollArea } from "@/components/ui/scroll-area";
import { DeviceCard } from "@/components/adboard/device-card";
import { WirelessAdb } from "@/components/adboard/wireless-adb";
import type { Device } from "@/lib/devices/types";
import type { SelectionEvent } from "@/hooks/use-adboard";
import { useMemo } from "react";
import { useStoredString } from "@/hooks/use-stored-flag";
import { NO_GROUP, groupChoices, matchesGroup } from "@/lib/access/access-core";
import { fieldClass } from "@/components/adboard/desk/access-ui";
import { cn } from "@/lib/utils";

interface DeviceGridProps {
  devices: Device[];
  activeId: string | null;
  selectedIds: Set<string>;
  onSelect: (event: SelectionEvent) => void;
  onToggleSelected: (deviceId: string, selected: boolean) => void;
  /** When true, group cards under HOSTS headings (Windows / LXC / …). */
  groupByHost?: boolean;
  /** The container already titles the list "Devices": only show "Hosts". */
  hostsHeadingOnly?: boolean;
  /** Desktop panel: flat one-column rows (see DeviceCard). */
  dense?: boolean;
}

function hostKey(device: Device): string {
  return device.hostId || device.host || "local";
}

function hostLabel(device: Device): string {
  return device.host || device.hostId || "local";
}

export function DeviceGrid({
  devices: allDevices,
  activeId,
  selectedIds,
  onSelect,
  onToggleSelected,
  groupByHost = true,
  hostsHeadingOnly = false,
  dense = false,
}: DeviceGridProps) {
  // Phones can be tagged with groups: when any are, a filter above the list narrows it to one group.
  const [storedFilter, setStoredFilter] = useStoredString("adboard-group-filter");
  const choices = useMemo(() => groupChoices(allDevices), [allDevices]);
  const filter = storedFilter && (storedFilter === NO_GROUP || choices.some((choice) => choice.id === storedFilter)) ? storedFilter : "";
  const devices = useMemo(() => allDevices.filter((device) => matchesGroup(device, filter)), [allDevices, filter]);
  const groups = useMemo(() => {
    if (!groupByHost) {
      return [{ key: "all", label: "DEVICES", devices }];
    }
    const map = new Map<string, { label: string; devices: Device[] }>();
    for (const device of devices) {
      const key = hostKey(device);
      const existing = map.get(key);
      if (existing) {
        existing.devices.push(device);
      } else {
        map.set(key, { label: hostLabel(device), devices: [device] });
      }
    }
    return [...map.entries()]
      .sort((a, b) => a[1].label.localeCompare(b[1].label))
      .map(([key, value]) => ({ key, ...value }));
  }, [devices, groupByHost]);

  const multiHost = groups.length > 1;

  return (
    <section className="flex min-h-0 flex-1 flex-col gap-3">
      {(multiHost || !hostsHeadingOnly) && (
        <h2 className="t-heading text-[var(--pc-ink)]">
          {multiHost ? "Hosts" : "Devices"}
        </h2>
      )}
      {choices.length > 0 && (
        <select
          aria-label="Show phones in group"
          data-group-filter
          value={filter}
          onChange={(event) => setStoredFilter(event.target.value)}
          className={cn(fieldClass, "w-full px-2")}
        >
          <option value="">All phones</option>
          {choices.map((choice) => (
            <option key={choice.id} value={choice.id}>
              {choice.name}
            </option>
          ))}
          <option value={NO_GROUP}>No group</option>
        </select>
      )}
      <WirelessAdb />
      {filter && devices.length === 0 && <p className="text-sm text-[var(--pc-muted)]">No phones in this group.</p>}
      <ScrollArea className="min-h-0 flex-1">
        <div className="flex flex-col gap-4 pr-2">
          {groups.map((group) => (
            <div key={group.key} className="flex flex-col gap-2">
              {multiHost && (
                <div className="flex items-baseline justify-between gap-2">
 <h3 className="text-meta text-[var(--pc-muted)]">
                    {group.label}
                  </h3>
                  <span className="text-meta text-[var(--pc-muted)]">
                    {group.devices.filter((d) => d.status === "online").length}/
                    {group.devices.length}
                  </span>
                </div>
              )}
              <div className={dense ? "flex flex-col gap-0.5" : "grid grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-1 xl:grid-cols-2"}>
                {group.devices.map((device) => (
                  <DeviceCard
                    key={device.id}
                    device={device}
                    isActive={device.id === activeId}
                    isSelected={selectedIds.has(device.id)}
                    onSelect={onSelect}
                    onToggleSelected={onToggleSelected}
                    showHost={!multiHost}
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

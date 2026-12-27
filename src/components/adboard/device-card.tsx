"use client";

import { countRender } from "@/lib/video/perf-core";
import { Checkbox } from "@/components/ui/checkbox";
import { memo, useRef, useState } from "react";
import { cn } from "@/lib/utils";
import { formatResolution } from "@/lib/devices/coords";
import type { Device } from "@/lib/devices/types";
import type { SelectionEvent } from "@/hooks/use-adboard";
import { DeviceMenu } from "@/components/adboard/device-menu";
import { Eye } from "lucide-react";
import { groupsOf, isViewOnly } from "@/lib/access/access-core";
import { GroupBadges } from "@/components/adboard/desk/access-ui";

interface DeviceCardProps {
  device: Device;
  isActive: boolean;
  isSelected: boolean;
  onSelect: (event: SelectionEvent) => void;
  onToggleSelected: (deviceId: string, selected: boolean) => void;
  /** Unused: cards no longer repeat the host line. Kept for callers. */
  showHost?: boolean;
  /** Desktop device list: one flat two-line row instead of the tall card. */
  dense?: boolean;
}

function statusLabel(status: Device["status"]) {
  switch (status) {
    case "online":
      return "Online";
    case "unauthorized":
      return "Unauthorized";
    case "stale":
      return "Unreachable";
    default:
      return "Offline";
  }
}

export const DeviceCard = memo(function DeviceCard({
  device,
  isActive,
  isSelected,
  onSelect,
  onToggleSelected,
  dense = false,
}: DeviceCardProps) {
  countRender("card");
  const offline = device.status !== "online";
  const [menu, setMenu] = useState(false);
  const menuButtonRef = useRef<HTMLButtonElement>(null);

  if (dense) {
    const dot =
      device.status === "online" ? "bg-[var(--pc-signal)]" : device.status === "unauthorized" ? "bg-[var(--pc-warn)]" : "bg-[var(--pc-muted)]";
    const detail =
      device.status === "online"
        ? [device.model, formatResolution(device.resolution.width, device.resolution.height)].filter(Boolean).join(" · ")
        : device.status === "unauthorized"
          ? "Authorize USB debugging on the device."
          : "Offline · device unreachable.";
    return (
      <div
        onContextMenu={(e) => {
          e.preventDefault();
          setMenu(true);
        }}
        data-device-card={device.id}
        data-active={isActive ? "1" : "0"}
        data-dense
        className={cn(
          "group relative flex w-full items-center rounded-lg border-l-2 pr-1",
          isActive
            ? "border-[var(--pc-accent)] bg-[var(--pc-accent-soft)]"
            : isSelected
              ? "border-[var(--pc-accent)]/40 bg-[var(--pc-panel)]/70"
              : "border-transparent hover:bg-[var(--pc-panel)]/70",
          offline && "opacity-70",
        )}
      >
        <label className="flex size-9 shrink-0 items-center justify-center pointer-coarse:size-11">
          <Checkbox
            checked={isSelected}
            data-device-check={device.id}
            aria-label={`Select ${device.name}`}
            onChange={(event) => onToggleSelected(device.id, event.target.checked)}
            onClick={(event) => event.stopPropagation()}
          />
        </label>
        <button
          type="button"
          onClick={(e) => onSelect({ deviceId: device.id, ctrlKey: e.ctrlKey, shiftKey: e.shiftKey, metaKey: e.metaKey })}
          className="flex min-h-11 min-w-0 flex-1 flex-col justify-center py-1 text-left"
        >
          <span className="flex min-w-0 items-center gap-1.5">
            <span aria-label={statusLabel(device.status)} className={cn("size-1.5 shrink-0 rounded-full", dot)} />
            <span data-card-name className="min-w-0 truncate t-device leading-5 text-[var(--pc-ink)]">
              {device.name}
            </span>
            {isViewOnly(device) && <Eye data-card-view-only aria-label="View only" className="size-3.5 shrink-0 text-[var(--pc-muted)]" />}
            {device.battery != null && (
              <span data-card-battery className="ml-auto shrink-0 text-xs text-[var(--pc-muted)]">
                {device.battery}%
              </span>
            )}
          </span>
          <span data-card-model title={detail} className="truncate pl-3 text-xs leading-4 text-[var(--pc-muted)]">
            {detail}
          </span>
          <GroupBadges groups={groupsOf(device)} className="pl-3 pt-0.5" />
        </button>
        <button
          ref={menuButtonRef}
          type="button"
          aria-label={`Actions for ${device.name}`}
          aria-haspopup="menu"
          aria-expanded={menu}
          className="flex size-9 shrink-0 items-center justify-center rounded-md text-lg leading-none pointer-coarse:size-11 text-[var(--pc-muted)] hover:bg-[var(--pc-accent-soft)]"
          onPointerDown={(event) => event.stopPropagation()}
          onClick={(event) => {
            event.stopPropagation();
            setMenu((open) => !open);
          }}
        >
          ⋯
        </button>
        {menu && <DeviceMenu device={device} anchor={menuButtonRef.current} onClose={() => setMenu(false)} />}
      </div>
    );
  }

  return (
    <div
      onContextMenu={(e) => {
        e.preventDefault();
        setMenu(true);
      }}
      data-device-card={device.id}
      data-active={isActive ? "1" : "0"}
      className={cn(
        "group relative w-full rounded-xl border py-2 pl-1 pr-1 text-left transition-colors",
        "min-h-11 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--pc-accent)]",
        isActive
          ? "border-[var(--pc-accent)] bg-[var(--pc-panel)]"
          : isSelected
            ? "border-[var(--pc-accent)]/50 bg-[var(--pc-panel)]/90"
            : "border-[var(--pc-line)] bg-[var(--pc-panel)]/55 hover:border-[var(--pc-accent)]/35",
        offline && "opacity-70",
      )}
    >
      <div className="flex items-start">
        <label className="flex h-11 w-11 shrink-0 items-center justify-center">
          <Checkbox
            checked={isSelected}
            data-device-check={device.id}
            aria-label={`Select ${device.name}`}
            onChange={(event) => onToggleSelected(device.id, event.target.checked)}
            onClick={(event) => event.stopPropagation()}
          />
        </label>
      <button
        type="button"
        onClick={(e) =>
          onSelect({
            deviceId: device.id,
            ctrlKey: e.ctrlKey,
            shiftKey: e.shiftKey,
            metaKey: e.metaKey,
          })
        }
        className="block min-h-11 min-w-0 flex-1 pr-10 text-left"
      >
        <span className="flex min-w-0 items-center gap-1.5">
          <span data-card-name className="min-w-0 break-words t-device leading-5 text-[var(--pc-ink)]">
            {device.name}
          </span>
          {isViewOnly(device) && <Eye data-card-view-only aria-label="View only" className="size-3.5 shrink-0 text-[var(--pc-muted)]" />}
        </span>
        <span className="mt-1 flex min-w-0 flex-col items-start gap-0.5 text-xs leading-4 text-[var(--pc-muted)]">
          <span
            className={cn(
 "inline-flex items-center gap-1 text-meta ",
              device.status === "online"
                ? "text-[var(--pc-signal)]"
                : device.status === "unauthorized"
                  ? "text-[var(--pc-warn)]"
                  : "text-[var(--pc-muted)]",
            )}
          >
            <span
              className={cn(
                "h-1.5 w-1.5 rounded-full",
                device.status === "online"
                  ? "bg-[var(--pc-signal)]"
                  : device.status === "unauthorized"
                    ? "bg-[var(--pc-warn)]"
                    : "bg-[var(--pc-muted)]",
              )}
            />
            {statusLabel(device.status)}
          </span>
          <span data-card-model className="max-w-full break-words">
            {device.model}
          </span>
          <span data-card-resolution className="max-w-full break-words font-mono text-meta">
            {formatResolution(device.resolution.width, device.resolution.height)}
          </span>
          <GroupBadges groups={groupsOf(device)} />
          {(device.battery != null || device.temperatureC != null) && (
            <span className="flex flex-wrap gap-x-2">
              {device.battery != null && (
                <span data-card-battery className="text-meta">
                  {device.battery}%
                </span>
              )}
              {device.temperatureC != null && (
                <span data-card-temperature className="text-meta">
                  {device.temperatureC.toFixed(1)}°C
                </span>
              )}
            </span>
          )}
        </span>
      </button>
      </div>
      <button
        ref={menuButtonRef}
        type="button"
        aria-label={`Actions for ${device.name}`}
        aria-haspopup="menu"
        aria-expanded={menu}
        className="absolute right-1 top-1 flex h-11 w-11 items-center justify-center rounded-lg text-lg leading-none text-[var(--pc-muted)] hover:bg-[var(--pc-accent-soft)]"
        onPointerDown={(event) => event.stopPropagation()}
        onClick={(event) => {
          event.stopPropagation();
          setMenu((open) => !open);
        }}
      >
        ⋯
      </button>
      {menu && (
        <DeviceMenu
          device={device}
          anchor={menuButtonRef.current}
          onClose={() => setMenu(false)}
        />
      )}

      {offline && (
        <p className="mt-1.5 text-meta text-[var(--pc-warn)]">
          {device.status === "unauthorized"
            ? "Authorize USB debugging on the device."
            : "Device unreachable."}
        </p>
      )}
    </div>
  );
});

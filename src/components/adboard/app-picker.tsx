"use client";

import { useId, useState } from "react";
import { Checkbox } from "@/components/ui/checkbox";
import { fieldClass } from "@/components/adboard/desk/access-ui";
import { ScannedAppText, useScannedApp } from "@/components/adboard/scanned-app";
import type { AppMeta } from "@/lib/api/app-icon";
import { matchesSearch } from "@/lib/desk/apps";
import { scanApps } from "@/lib/desk/scan-apps";
import { parseDisplayKey } from "@/lib/devices/virtual-display";
import type { Device } from "@/lib/devices/types";
import { cn } from "@/lib/utils";

/**
 * An app of one phone: type its package, or list the phone's apps and pick one.
 * The list is asked for only when it is opened.
 */
export function AppPicker({
  device,
  label,
  value,
  onChange,
  placeholder,
  inputProps,
}: {
  device: Device;
  label: string;
  value: string;
  onChange: (value: string) => void;
  placeholder?: string;
  inputProps?: Record<`data-${string}`, string | boolean>;
}) {
  const listId = useId();
  const [open, setOpen] = useState(false);
  const [found, setFound] = useState<string[] | null>(null);
  const [scanning, setScanning] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [system, setSystem] = useState(false);
  const [search, setSearch] = useState("");
  const [labels, setLabels] = useState<Record<string, string | null>>({});
  // Apps belong to the phone, also when a virtual display asks for them.
  const serial = parseDisplayKey(device.serial)?.serial ?? device.serial;

  async function scan(all: boolean) {
    setScanning(true);
    setError(null);
    try {
      setFound(await scanApps(device, all));
    } catch (e) {
      setFound(null);
      setError(e instanceof Error ? e.message : "The phone's apps could not be read.");
    } finally {
      setScanning(false);
    }
  }

  const visible = (found ?? []).filter((pkg) => matchesSearch(pkg, labels[pkg], search));

  return (
    <div className="flex min-w-0 flex-col gap-2" data-app-picker>
      <div className="flex items-end gap-2">
        <label className="flex min-w-0 flex-1 flex-col gap-1 text-sm text-[var(--pc-ink)]">
          {label}
          <input
            className={cn(fieldClass, "w-full pointer-fine:h-11 pointer-fine:min-h-11")}
            value={value}
            placeholder={placeholder}
            spellCheck={false}
            autoCapitalize="off"
            autoCorrect="off"
            onChange={(event) => onChange(event.target.value)}
            data-mono
            {...inputProps}
          />
        </label>
        <button
          type="button"
          className="pc-toggle pc-toggle-md shrink-0"
          aria-expanded={open}
          aria-controls={open ? listId : undefined}
          onClick={() => {
            setOpen(!open);
            if (!open && !found) void scan(system);
          }}
          data-app-picker-open
        >
          {open ? "Hide apps" : "Choose…"}
        </button>
      </div>
      {open && (
        <div id={listId} className="flex min-w-0 flex-col gap-2">
          <input
            value={search}
            onChange={(event) => setSearch(event.target.value)}
            // Enter picks the only match; it must not submit the form around this.
            onKeyDown={(event) => {
              if (event.key !== "Enter") return;
              event.preventDefault();
              if (visible.length !== 1) return;
              onChange(visible[0]);
              setOpen(false);
            }}
            placeholder="Search apps (name or package)"
            aria-label="Search the phone's apps"
            className={cn(fieldClass, "w-full pointer-fine:h-11 pointer-fine:min-h-11")}
            data-app-picker-search
          />
          <ul className="flex max-h-56 flex-col gap-1 overflow-y-auto rounded-xl border border-[var(--pc-line)] p-1" aria-label={`Apps on ${device.name}`} data-app-picker-list>
            {scanning && <li className="px-2 py-2 text-xs text-[var(--pc-muted)]">Reading the phone&apos;s apps…</li>}
            {error && <li className="px-2 py-2 text-xs text-[var(--pc-warn)]">{error}</li>}
            {!scanning && found && visible.length === 0 && (
              <li className="px-2 py-2 text-xs text-[var(--pc-muted)]">{found.length === 0 ? "No apps found." : `No app matches “${search}”.`}</li>
            )}
            {!scanning &&
              visible.map((pkg) => (
                <PickRow
                  key={pkg}
                  pkg={pkg}
                  serial={serial}
                  chosen={value.trim().replace(/^\+/, "").split("/")[0] === pkg}
                  onPick={() => {
                    onChange(pkg);
                    setOpen(false);
                  }}
                  onMeta={(meta) => setLabels((prev) => (prev[pkg] === meta?.label ? prev : { ...prev, [pkg]: meta?.label ?? null }))}
                />
              ))}
          </ul>
          <label className="flex min-h-6 items-center gap-2 text-xs text-[var(--pc-muted)] pointer-coarse:min-h-11">
            <Checkbox
              checked={system}
              disabled={scanning}
              onChange={(event) => {
                setSystem(event.target.checked);
                void scan(event.target.checked);
              }}
              data-app-picker-system
            />
            Include system apps
          </label>
        </div>
      )}
    </div>
  );
}

function PickRow({
  pkg,
  serial,
  chosen,
  onPick,
  onMeta,
}: {
  pkg: string;
  serial: string;
  chosen: boolean;
  onPick: () => void;
  onMeta: (meta: AppMeta | null) => void;
}) {
  const { ref, title, iconUrl } = useScannedApp<HTMLLIElement>(serial, pkg, onMeta);
  return (
    <li ref={ref}>
      <button
        type="button"
        aria-pressed={chosen}
        onClick={onPick}
        className={cn(
          "flex min-h-11 w-full items-center gap-2 rounded-lg px-2 py-1 text-left hover:bg-[var(--pc-accent-soft)] focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-[var(--pc-accent)]",
          chosen && "bg-[var(--pc-accent-soft)]",
        )}
        data-app-picker-row={pkg}
      >
        <ScannedAppText pkg={pkg} title={title} iconUrl={iconUrl} />
      </button>
    </li>
  );
}

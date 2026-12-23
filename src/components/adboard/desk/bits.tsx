"use client";

import { Check, Minus, X } from "lucide-react";
import { Checkbox } from "@/components/ui/checkbox";
import { useEffect, useId, useRef, useState } from "react";
import { useFocusTrap } from "@/hooks/use-focus-trap";
import { BodyPortal, phoneSheetProps } from "@/components/ui/body-portal";
import type { Device, DeviceOpResult } from "@/lib/devices/types";
import { cn, sentenceCase } from "@/lib/utils";

/** Shown instead of an empty list: what the list is for, and the next step. */
export function EmptyState({
  title,
  children,
  action,
}: {
  title: string;
  children?: React.ReactNode;
  action?: React.ReactNode;
}) {
  return (
    <div className="rounded-xl border border-dashed border-[var(--pc-line)] p-4 text-center">
      <p className="text-sm font-semibold text-[var(--pc-ink)]">{title}</p>
      {children && <p className="mt-1 text-sm text-[var(--pc-muted)]">{children}</p>}
      {action && <div className="mt-3 flex justify-center">{action}</div>}
    </div>
  );
}

/** `clean`: the Clean design (larger heading, wider section gap). Pages opt in. */
export function PanelFrame({
  title,
  children,
  panel,
  clean = false,
  description,
  titleClassName,
}: {
  title: string;
  panel: string;
  children: React.ReactNode;
  clean?: boolean;
  /** Clean design: one muted line under the title. */
  description?: string;
  /** Extra classes for the heading, e.g. to hide it where the app bar already names the page. */
  titleClassName?: string;
}) {
  return (
    <section
      data-desk-panel={panel}
      className={cn("flex min-h-0 min-w-0 flex-1 flex-col overflow-y-auto", clean ? "pc-clean gap-4" : "gap-3")}
    >
      <h2
        className={cn(
          "font-display font-semibold text-[var(--pc-ink)]",
          clean ? "text-xl" : "text-lg",
          titleClassName,
        )}
      >
        {title}
      </h2>
      {clean && description && <p className="-mt-3 text-sm text-[var(--pc-muted)]">{description}</p>}
      {children}
    </section>
  );
}

export function TargetChecks({
  devices,
  checked,
  onChange,
}: {
  devices: Device[];
  checked: Set<string>;
  onChange: (next: Set<string>) => void;
}) {
  return (
    <fieldset className="flex flex-col gap-1">
 <legend className="mb-1 text-meta text-[var(--pc-muted)]">
        Target devices
      </legend>
      {devices.map((device) => (
        <label key={device.id} className="pc-choice-row">
          <Checkbox
            checked={checked.has(device.id)}
            onChange={() => {
              const next = new Set(checked);
              if (next.has(device.id)) next.delete(device.id);
              else next.add(device.id);
              onChange(next);
            }}
          />
          <span className="font-medium">{device.name}</span>
          {device.platform === "ios" && <span className="text-meta text-[var(--pc-muted)]">iPhone</span>}
 <span className={`ml-auto text-meta ${device.status === "online" ? "text-[var(--pc-signal)]" : "text-[var(--pc-muted)]"}`}>
            {sentenceCase(device.status)}
          </span>
        </label>
      ))}
    </fieldset>
  );
}

export function useChecked(devices: Device[], preferred: Device[]) {
  const [checked, setChecked] = useState<Set<string>>(() => {
    const ids = preferred.length > 0 ? preferred.map((device) => device.id) : devices.slice(0, 1).map((d) => d.id);
    return new Set(ids);
  });
  return [checked, setChecked] as const;
}

export function picked(devices: Device[], checked: Set<string>) {
  return devices.filter((device) => checked.has(device.id));
}

export interface ResultRow {
  deviceId: string;
  deviceName: string;
  state: "ok" | "error" | "skipped";
  detail?: string;
}

export function rowsFromCommand(
  devices: Device[],
  checked: Set<string>,
  results: DeviceOpResult[],
): ResultRow[] {
  return devices.map((device) => {
    if (!checked.has(device.id)) {
      return { deviceId: device.id, deviceName: device.name, state: "skipped", detail: "Skipped" };
    }
    const result = results.find((row) => row.deviceId === device.id);
    if (!result) {
      return { deviceId: device.id, deviceName: device.name, state: "error", detail: "No result" };
    }
    return {
      deviceId: device.id,
      deviceName: device.name,
      state: result.ok ? "ok" : "error",
      detail: result.ok ? result.output || "Done" : result.error || "Failed",
    };
  });
}

export function ResultList({ rows }: { rows: ResultRow[] }) {
  if (rows.length === 0) return null;
  return (
    <ul data-op-results className="flex flex-col gap-1 text-xs">
      {rows.map((row) => (
        <li key={row.deviceId} className="flex items-baseline gap-3">
          <span className="w-24 shrink-0 text-[var(--pc-ink)]">{row.deviceName}</span>
          <span
            className={cn(
              "inline-flex items-center gap-1",
              row.state === "ok" && "text-[var(--pc-signal)]",
              row.state === "error" && "text-[var(--pc-warn)]",
              row.state === "skipped" && "text-[var(--pc-muted)]",
            )}
          >
            {row.state === "ok" ? (
              <Check className="size-4 shrink-0" strokeWidth={1.5} aria-label="done" />
            ) : row.state === "error" ? (
              <X className="size-4 shrink-0" strokeWidth={1.5} aria-label="failed" />
            ) : (
              <Minus className="size-4 shrink-0" strokeWidth={1.5} aria-label="skipped" />
            )}
            {row.detail}
          </span>
        </li>
      ))}
    </ul>
  );
}

export function ConfirmDialog({
  title,
  body,
  confirmLabel,
  busy,
  onCancel,
  onConfirm,
  /** When set, confirm stays disabled until the typed value matches (case-insensitive). */
  requirePhrase,
}: {
  title: string;
  body: React.ReactNode;
  confirmLabel: string;
  busy?: boolean;
  onCancel: () => void;
  onConfirm: () => void;
  requirePhrase?: string;
}) {
  const cancelRef = useRef<HTMLButtonElement>(null);
  const dialogRef = useRef<HTMLDivElement>(null);
  useFocusTrap(dialogRef);
  const titleId = useId();
  const [typed, setTyped] = useState("");
  const phraseOk =
    !requirePhrase || typed.trim().toLowerCase() === requirePhrase.trim().toLowerCase();
  useEffect(() => {
    cancelRef.current?.focus();
  }, []);
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") onCancel();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onCancel]);
  return (
    <BodyPortal>
    <div data-confirm-open className="fixed inset-0 z-[var(--z-confirm)] flex items-center justify-center bg-black/40 p-4" {...phoneSheetProps()}>
      <div
        ref={dialogRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        className="w-full max-w-sm rounded-xl border border-[var(--pc-line)] bg-[var(--pc-paper)] p-4 shadow-lg"
      >
        <h3 id={titleId} className="t-heading text-[var(--pc-ink)]">
          {title}
        </h3>
        <div className="mt-2 text-sm text-[var(--pc-muted)]">{body}</div>
        {requirePhrase && (
          <label className="mt-3 flex flex-col gap-1 text-sm text-[var(--pc-ink)]">
            <span>
              Type <span className="font-mono font-medium">{requirePhrase}</span> to confirm
            </span>
            <input
              data-confirm-phrase
              value={typed}
              autoComplete="off"
              spellCheck={false}
              onChange={(event) => setTyped(event.target.value)}
              className="h-11 min-h-11 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)] px-2 text-xs text-[var(--pc-ink)]"
            />
          </label>
        )}
        <div className="mt-4 flex justify-end gap-2">
          <button
            ref={cancelRef}
            type="button"
            className="h-11 min-h-11 rounded-xl border border-[var(--pc-line)] px-3 text-sm"
            onClick={onCancel}
          >
            Cancel
          </button>
          <button
            type="button"
            disabled={busy || !phraseOk}
            className="h-11 min-h-11 rounded-xl bg-[var(--pc-accent-fill)] px-3 text-sm font-medium text-white disabled:opacity-60"
            onClick={onConfirm}
          >
            {confirmLabel}
          </button>
        </div>
      </div>
    </div>
    </BodyPortal>
  );
}

export function TextField({
  label,
  value,
  onChange,
  placeholder,
}: {
  label: string;
  value: string;
  onChange: (value: string) => void;
  placeholder?: string;
}) {
  return (
    <label className="flex flex-col gap-1 text-sm text-[var(--pc-ink)]">
      {label}
      <input
        value={value}
        placeholder={placeholder}
        onChange={(event) => onChange(event.target.value)}
        className="h-11 min-h-11 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)] px-2 text-xs text-[var(--pc-ink)]"
      />
    </label>
  );
}

export function PrimaryButton({
  children,
  onClick,
  disabled,
  type = "button",
  className,
}: {
  children: React.ReactNode;
  onClick?: () => void;
  disabled?: boolean;
  type?: "button" | "submit";
  className?: string;
}) {
  return (
    <button
      type={type}
      disabled={disabled}
      onClick={onClick}
      className={cn(
        "h-11 min-h-11 rounded-xl bg-[var(--pc-accent-fill)] px-4 text-sm font-semibold text-white disabled:opacity-60",
        className,
      )}
    >
      {children}
    </button>
  );
}

export function formatSeen(ms?: number) {
  if (!ms) return "—";
  return new Date(ms).toLocaleTimeString();
}

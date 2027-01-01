"use client";

import { RectangleVertical } from "lucide-react";
import { useState, type ReactNode } from "react";
import { ChoiceGroup } from "@/components/ui/choice-group";
import { SwitchRow } from "@/components/ui/switch";
import { Toggle } from "@/components/ui/toggle";
import { ConfirmDialog, type ResultRow } from "@/components/adboard/desk/bits";
import { changePortrait, usePortraitForced, type ForcePortraitModel } from "@/hooks/use-force-portrait";
import { PORTRAIT_HINT, ROTATE_HINT, parsePortrait, portraitTargets, type PortraitMode } from "@/lib/devices/force-portrait";
import type { Device } from "@/lib/devices/types";
import { cn } from "@/lib/utils";

const STRICT_LABEL = "Force landscape apps too (Strict)";
const MUTED = "text-meta leading-snug text-[var(--pc-muted)] [overflow-wrap:anywhere]";

/**
 * Force portrait for the phones being driven. `switches` in the phone's Tools, `toggles` in More tools. Nothing is drawn
 * when no target is an Android phone of its own (an iPhone, a virtual display).
 */
export function ForcePortraitControl({ portrait, disabled, look, icon }: { portrait: ForcePortraitModel; disabled?: boolean; look: "switches" | "toggles"; icon?: boolean }) {
  if (!portrait.shown) return null;
  const off = disabled || portrait.busy || !portrait.available;
  const strictOff = off || !portrait.strictSupported;
  const name = `Force portrait${portrait.names ? `: ${portrait.names}` : ""}`;
  const strictName = `${STRICT_LABEL}${portrait.names ? `: ${portrait.names}` : ""}`;
  const strictText = portrait.strictSupported ? undefined : "Not supported on this Android version";
  const label: ReactNode = icon ? (
    <span className="flex items-center gap-2">
      <RectangleVertical className="size-4" aria-hidden />
      Force portrait
    </span>
  ) : (
    "Force portrait"
  );
  const lines = (
    <div className="flex w-full basis-full flex-col gap-0.5 px-1">
      {/* First: in a short list on a phone, what comes last is below the edge. */}
      <p role="status" data-force-portrait-note className={cn(MUTED, !portrait.note && "hidden", /not change|not supported|did not/i.test(portrait.note ?? "") && "text-[var(--pc-warn)]")}>
        {portrait.note}
      </p>
      <p className={MUTED}>{PORTRAIT_HINT}</p>
      {look === "toggles" && portrait.on && strictText && <p className={MUTED}>Strict: {strictText.toLowerCase()}.</p>}
      {portrait.mixed && <p className={MUTED}>{portrait.mixed}</p>}
    </div>
  );
  if (look === "toggles") {
    return (
      <>
        <Toggle size="md" pressed={portrait.on} disabled={off} aria-label={name} onPressedChange={(on) => portrait.set(on ? "lock" : "off")} data-force-portrait>
          <RectangleVertical className="size-4" aria-hidden />
          Force portrait
        </Toggle>
        {portrait.on && (
          <Toggle size="md" pressed={portrait.strict} disabled={strictOff} aria-label={strictName} onPressedChange={(on) => portrait.set(on ? "strict" : "lock")} data-force-portrait-strict>
            {STRICT_LABEL}
          </Toggle>
        )}
        {lines}
      </>
    );
  }
  return (
    <div className="flex min-w-0 flex-col" data-force-portrait-block>
      <div className="flex min-w-0 flex-wrap gap-x-4 [&>*]:flex-1 [&>*]:basis-44">
        <SwitchRow label={label} aria-label={name} checked={portrait.on} disabled={off} onChange={(event) => portrait.set(event.target.checked ? "lock" : "off")} data-force-portrait />
        {portrait.on && (
          <SwitchRow
            label={STRICT_LABEL}
            description={strictText}
            aria-label={strictName}
            checked={portrait.strict}
            disabled={strictOff}
            onChange={(event) => portrait.set(event.target.checked ? "strict" : "lock")}
            data-force-portrait-strict
          />
        )}
      </div>
      {lines}
    </div>
  );
}

/** Beside Rotate, while Force portrait is on: what Rotate does then. */
export function RotateHint({ ids, className }: { ids: readonly string[]; className?: string }) {
  if (!usePortraitForced(ids)) return null;
  return (
    <p className={cn(MUTED, "w-full", className)} data-rotate-hint>
      {ROTATE_HINT}
    </p>
  );
}

/** What the question before changing several phones says. */
export function PortraitQuestion({ chosen, mode }: { chosen: readonly Device[]; mode: PortraitMode }) {
  const { phones, leftOut } = portraitTargets(chosen);
  return (
    <div className="flex flex-col gap-2 [overflow-wrap:anywhere]" data-portrait-question>
      <p>{phones.map((phone) => phone.name).join(", ")}</p>
      {leftOut && <p>{leftOut}</p>}
      <p>
        {mode === "off"
          ? "Each phone gets back the rotation it had before. A phone ADBoard has no earlier state for gets auto-rotate switched on."
          : mode === "strict"
            ? "Locks each phone upright, and its landscape apps and games too where Android supports it. It stays on the phone until you turn it off."
            : "Locks each phone upright. It stays on the phone until you turn it off."}
      </p>
    </div>
  );
}

/** Manage → Actions: Force portrait for the ticked phones. More than one is asked about first. */
export function ForcePortraitBatch({ chosen, onRows }: { chosen: Device[]; onRows: (rows: ResultRow[]) => void }) {
  const [mode, setMode] = useState<"lock" | "strict">("lock");
  const [asking, setAsking] = useState<PortraitMode | null>(null);
  const [busy, setBusy] = useState(false);
  const { phones, leftOut } = portraitTargets(chosen);

  const run = async (wanted: PortraitMode) => {
    setBusy(true);
    const { results } = await changePortrait(phones, wanted);
    onRows(
      results.map((result) => {
        const now = parsePortrait(result.output);
        const is = now?.mode === "strict" ? "Force portrait on, strict." : now?.mode === "lock" ? "Force portrait on, standard lock." : "Force portrait off.";
        return {
          deviceId: result.deviceId ?? "",
          deviceName: result.deviceName ?? "Phone",
          state: result.ok ? "ok" : "error",
          detail: result.ok ? `${is}${now?.note ? ` ${now.note}` : ""}` : result.error || "Failed",
        };
      }),
    );
    setBusy(false);
    setAsking(null);
  };
  const ask = (wanted: PortraitMode) => (phones.length > 1 ? setAsking(wanted) : void run(wanted));
  const many = `${phones.length} phones`;

  return (
    <section className="flex flex-col gap-3 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)] p-4" data-portrait-batch>
      <div className="flex flex-col gap-1">
        <h3 className="t-heading text-[var(--pc-ink)]">Force portrait</h3>
        <p className="text-xs text-[var(--pc-muted)]">{PORTRAIT_HINT}</p>
      </div>
      <ChoiceGroup label="Force portrait mode" className="flex flex-wrap gap-2">
        {(
          [
            ["lock", "Standard"],
            ["strict", "Strict"],
          ] as const
        ).map(([id, label]) => (
          <button
            key={id}
            type="button"
            role="radio"
            aria-checked={mode === id}
            data-active={mode === id}
            className="pc-toggle pc-toggle-md min-h-11 px-3 text-sm"
            onClick={() => setMode(id)}
          >
            {label}
          </button>
        ))}
      </ChoiceGroup>
      <div className="flex flex-wrap gap-2">
        {(
          [
            [mode, "Turn on"],
            ["off", "Turn off"],
          ] as const
        ).map(([wanted, label]) => (
          <button
            key={label}
            type="button"
            aria-label={`${label} Force portrait`}
            disabled={busy || phones.length === 0}
            onClick={() => ask(wanted)}
            className="h-11 rounded-lg border border-[var(--pc-line)] bg-[var(--pc-panel)] px-3 text-sm disabled:opacity-60"
          >
            {label}
          </button>
        ))}
      </div>
      {(leftOut || phones.length === 0) && (
        <p className="text-meta text-[var(--pc-muted)]" data-portrait-skipped>
          {phones.length === 0 ? "Tick an online Android phone to use this. " : ""}
          {leftOut}
        </p>
      )}
      {asking && (
        <ConfirmDialog
          title={asking === "off" ? `Turn Force portrait off on ${many}?` : `Force portrait on ${many}?`}
          body={<PortraitQuestion chosen={chosen} mode={asking} />}
          confirmLabel={asking === "off" ? "Turn off" : "Turn on"}
          busy={busy}
          onCancel={() => setAsking(null)}
          onConfirm={() => void run(asking)}
        />
      )}
    </section>
  );
}

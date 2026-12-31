"use client";

import { useId, useState } from "react";
import { CUSTOM_LIMITS, checkDraft, draftOf, sameValues, type StreamDraft, type StreamValues } from "@/lib/scrcpy/stream-settings";
import { cn } from "@/lib/utils";

/**
 * The three values of a Custom stream. What is typed stays here until Apply, which restarts the phones' video once; a
 * value out of range says so and cannot be applied.
 */
export function CustomStreamFields({
  applied,
  inUse,
  disabled,
  onApply,
  onDraft,
  onDiscard,
}: {
  /** The Custom values saved last. */
  applied: StreamValues;
  /** Custom is what the phones stream with now. Otherwise the saved values wait for Apply as well. */
  inUse: boolean;
  disabled?: boolean;
  /** Resolves to false when no phone took them: they stay in the fields. */
  onApply: (values: StreamValues) => Promise<boolean>;
  /** What is typed, when it is valid. */
  onDraft?: (values: StreamValues | null) => void;
  onDiscard?: () => void;
}) {
  const id = useId();
  const [draft, setDraft] = useState<StreamDraft | null>(null);
  const [busy, setBusy] = useState(false);
  const shown = draft ?? draftOf(applied);
  const { values, errors } = checkDraft(shown);
  const dirty = !inUse || !values || !sameValues(values, applied);
  const edit = (patch: Partial<StreamDraft>) => {
    const next = { ...shown, ...patch };
    setDraft(next);
    onDraft?.(checkDraft(next).values);
  };
  const clear = () => {
    setDraft(null);
    onDraft?.(null);
  };
  const submit = async () => {
    if (!values || !dirty || busy || disabled) return;
    setBusy(true);
    try {
      if (await onApply(values)) clear();
    } finally {
      setBusy(false);
    }
  };

  const field = (key: keyof StreamDraft, label: string, unit: string, range: string, limits: { min: number; max: number }, step: number, attr: Record<`data-${string}`, string>) => (
    <div className="flex min-w-0 flex-col gap-1">
      <label htmlFor={`${id}-${key}`} className="text-xs text-[var(--pc-ink)]">
        {label}
      </label>
      <span className="flex items-center gap-1.5">
        <input
          id={`${id}-${key}`}
          type="number"
          inputMode={step < 1 ? "decimal" : "numeric"}
          min={limits.min}
          max={limits.max}
          step={step}
          value={shown[key]}
          disabled={disabled || busy}
          aria-invalid={errors[key] ? true : undefined}
          aria-describedby={`${id}-${key}-note`}
          onChange={(event) => edit({ [key]: event.target.value })}
          className={cn(
            "h-11 w-full min-w-0 max-w-32 rounded-xl border bg-[var(--pc-paper)] px-2 text-sm text-[var(--pc-ink)] outline-none focus-visible:border-[var(--pc-accent)] disabled:opacity-45",
            errors[key] ? "border-[var(--pc-warn)]" : "border-[var(--pc-line)]",
          )}
          {...attr}
        />
        <span className="text-meta text-[var(--pc-muted)]">{unit}</span>
      </span>
      <span id={`${id}-${key}-note`} className={cn("text-meta leading-snug", errors[key] ? "text-[var(--pc-warn)]" : "text-[var(--pc-muted)]")}>
        {errors[key] ?? range}
      </span>
    </div>
  );

  return (
    <form
      noValidate
      data-scrcpy-custom
      aria-label="Custom stream settings"
      className="@container flex w-full flex-col gap-3"
      onSubmit={(event) => {
        event.preventDefault();
        void submit();
      }}
    >
      <div className="grid gap-3 @md:grid-cols-3">
        {field("size", "Max stream resolution", "px", "Long edge, 120 to 4096. 0 = match phone's current size", CUSTOM_LIMITS.maxSize, 1, { "data-scrcpy-custom-size": "" })}
        {field("mbps", "Stream bitrate", "Mbps", "0.25 to 40", CUSTOM_LIMITS.bitRateMbps, 0.25, { "data-scrcpy-custom-bitrate": "" })}
        {field("fps", "Stream frame rate", "FPS", "5 to 120", CUSTOM_LIMITS.maxFps, 1, { "data-scrcpy-custom-fps": "" })}
      </div>
      <div className="flex flex-wrap items-center gap-2">
        <button type="submit" disabled={disabled || busy || !values || !dirty} className="pc-toggle pc-toggle-md" data-scrcpy-custom-apply>
          Apply stream settings
        </button>
        {(draft || (!inUse && onDiscard)) && (
          <button
            type="button"
            disabled={busy}
            className="pc-toggle pc-toggle-md"
            onClick={() => {
              clear();
              if (!inUse) onDiscard?.();
            }}
            data-scrcpy-custom-discard
          >
            Discard stream changes
          </button>
        )}
        <span role="status" className="text-meta text-[var(--pc-caution-text)]" data-scrcpy-unsaved={dirty ? "1" : "0"}>
          {dirty ? (values ? "Unsaved changes: Apply to restart streams" : "Unsaved changes: correct the marked value first") : ""}
        </span>
      </div>
    </form>
  );
}

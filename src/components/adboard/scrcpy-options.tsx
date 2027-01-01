"use client";

import { cn } from "@/lib/utils";
import { Toggle } from "@/components/ui/toggle";
import { useDesk } from "@/components/adboard/desk/desk-context";
import { ClipboardFields, ClipboardSyncRow } from "@/components/adboard/clipboard-tools";
import { CustomStreamFields } from "@/components/adboard/custom-stream-fields";
import { PHONE_DISPLAY_LABEL, PHONE_SIZES } from "@/lib/devices/display-size";
import { CUSTOM_DEFAULTS, STREAM_PRESETS, edgeText, presetText } from "@/lib/scrcpy/stream-settings";
import { usePhoneDisplaySize } from "@/hooks/use-phone-display-size";
import { useScrcpyOptions } from "@/hooks/use-scrcpy-options";
import { ForcePortraitControl } from "@/components/adboard/force-portrait";
import { useForcePortrait } from "@/hooks/use-force-portrait";
import { useStayAwake } from "@/hooks/use-stay-awake";
import { useQuietMode } from "@/hooks/use-quiet-mode";
import { Moon } from "lucide-react";
import { useStoredFlag } from "@/hooks/use-stored-flag";
import { CLIPBOARD_SYNC_KEY, useClipboardSyncStatus } from "@/hooks/use-clipboard-sync";
import { TouchHint } from "@/components/ui/touch-hint";

/**
 * Stream and phone switches beside the picture (More tools, the side dock). The full page is `desk/stream-settings.tsx`;
 * both use the same hooks and the same names.
 */
export function ScrcpyOptions({
  targetIds,
  serial,
  disabled,
  align = "center",
}: {
  targetIds: string[];
  serial: string | null;
  disabled?: boolean;
  /** `start`: rows fill the column edge to edge (side control dock). */
  align?: "center" | "start";
}) {
  const start = align === "start";
  const { options, apply, note, setNote, audioNote, audioError } = useScrcpyOptions({
    targetIds,
    serial,
    disabled,
  });
  const desk = useDesk();
  const targetDevices = desk.devices.filter((device) => targetIds.includes(device.id));
  const stayAwake = useStayAwake(targetDevices);
  const portrait = useForcePortrait(targetDevices);
  const quiet = useQuietMode();
  const [clipboardSync] = useStoredFlag(CLIPBOARD_SYNC_KEY, false);
  const clipboardStatus = useClipboardSyncStatus();
  const custom = options.quality === "custom";
  // What was switched last speaks last: an older note must not hide a refusal.
  const clearNotes = () => {
    setNote(null);
    stayAwake.clearNote();
    quiet.clearNote();
  };
  const change = (next: typeof options) => {
    clearNotes();
    return apply(next);
  };
  const displaySize = usePhoneDisplaySize(desk.devices, (said) => {
    clearNotes();
    setNote(said);
  });
  const preset = STREAM_PRESETS.find((item) => item.id === options.quality);

  return (
    <div className={cn("flex w-full shrink-0 flex-col gap-1", start ? "items-stretch" : "items-center")} data-scrcpy-options data-align={align}>
      {displaySize.dialog}
      <div
        className={cn(
          "flex w-full items-center gap-1.5",
          start
            ? "flex-wrap justify-start [&>*]:flex-1 [&>*]:basis-auto"
            : "flex-wrap justify-start",
        )}
      >
        <label
          className={cn(
            "flex min-h-11 shrink-0 gap-x-1.5 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)]/70 px-2",
            start ? "flex-col py-1" : "items-center",
          )}
        >
          <span className="text-meta text-[var(--pc-muted)]">Stream resolution</span>
          <select
            aria-label="Stream resolution, bitrate and FPS"
            data-scrcpy-quality
            disabled={disabled}
            value={options.quality}
            onChange={(event) => {
              void change({ ...options, quality: event.target.value });
            }}
            className="h-8 bg-transparent text-xs text-[var(--pc-ink)] outline-none"
          >
            {STREAM_PRESETS.map((item) => (
              <option key={item.id} value={item.id}>
                {item.label} ({edgeText(item.maxSize)})
              </option>
            ))}
            <option value="custom">Custom</option>
          </select>
        </label>
        <label
          className="flex h-11 shrink-0 items-center gap-1.5 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)]/70 px-2"
          title="H.265 uses less bandwidth at the same quality. A browser that cannot decode it gets it converted to H.264 on the ADBoard computer"
        >
          <span className="hidden text-meta text-[var(--pc-muted)] lg:inline">Stream codec</span>
          <select
            aria-label="Video codec of the phones"
            data-scrcpy-codec
            disabled={disabled}
            value={options.codec ?? "h264"}
            onChange={(event) => void change({ ...options, codec: event.target.value === "h265" ? "h265" : "h264" })}
            className="h-8 bg-transparent text-xs text-[var(--pc-ink)] outline-none"
          >
            <option value="h264">H.264</option>
            <option value="h265">H.265</option>
          </select>
        </label>
        {/* Its label always shows, on phones too: unlike the controls beside it, this one is not about the targets. */}
        <label
          className={cn(
            "flex min-h-11 shrink-0 gap-x-1.5 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)]/70 px-2",
            start ? "flex-col py-1" : "items-center",
          )}
        >
          <span className="text-meta text-[var(--pc-muted)]">{PHONE_DISPLAY_LABEL}, all phones</span>
          <select
            aria-label={`${PHONE_DISPLAY_LABEL} of all online Android phones`}
            data-display-size
            disabled={displaySize.phones.length === 0}
            value={displaySize.chosen}
            onChange={(event) => {
              if (event.target.value !== displaySize.chosen) displaySize.ask(event.target.value);
            }}
            className="h-8 bg-transparent text-xs text-[var(--pc-ink)] outline-none"
          >
            {PHONE_SIZES.map((item) => (
              <option key={item.id} value={item.id}>
                {item.label}
              </option>
            ))}
          </select>
        </label>
        <Toggle
          pressed={options.audio}
          onPressedChange={(on) => void change({ ...options, audio: on })}
          disabled={disabled}
          aria-label="Audio forwarding"
          data-scrcpy-audio
          size="md"
        >
          Audio
        </Toggle>
        <Toggle
          pressed={options.screenOff}
          onPressedChange={(on) => void change({ ...options, screenOff: on })}
          disabled={disabled}
          aria-label="Screen off"
          data-scrcpy-screen
          size="md"
        >
          Screen off
        </Toggle>
        <Toggle
          pressed={stayAwake.on}
          onPressedChange={(on) => {
            clearNotes();
            stayAwake.setOn(on);
          }}
          disabled={disabled || stayAwake.busy || !stayAwake.available}
          aria-label="Stay awake"
          title="Keep the phone awake while connected (does not turn the screen off)"
          data-scrcpy-stay-awake
          size="md"
        >
          Stay awake
        </Toggle>
        <Toggle
          pressed={quiet.on}
          onPressedChange={(on) => {
            clearNotes();
            quiet.toggle(on);
          }}
          disabled={quiet.busy || !quiet.available}
          aria-label="Quiet mode: all screens off and muted"
          title="Every online phone (not just the targets): screen off and sound muted"
          data-scrcpy-quiet
          size="md"
        >
          <Moon className="size-4" />
          Quiet Mode
        </Toggle>
        <TouchHint className="w-full basis-full px-0.5">
          Stay awake keeps the phone awake while it is connected and does not turn its screen off. Quiet Mode turns the screen off and mutes every
          online phone, not only the targets.
        </TouchHint>
        <ForcePortraitControl portrait={portrait} disabled={disabled} look="toggles" />
        <ClipboardFields targetIds={targetIds} serial={serial} disabled={disabled} start={start} setNote={setNote} />
      </div>
      {custom ? (
        <CustomStreamFields
          inUse
          disabled={disabled}
          applied={{
            maxSize: options.maxSize ?? CUSTOM_DEFAULTS.maxSize,
            videoBitRate: options.videoBitRate ?? CUSTOM_DEFAULTS.videoBitRate,
            maxFps: options.maxFps ?? CUSTOM_DEFAULTS.maxFps,
          }}
          onApply={(values) => change({ ...options, ...values })}
        />
      ) : (
        <p data-scrcpy-quality-hint className={cn("text-meta text-[var(--pc-muted)]", start && "px-0.5")}>
          {preset ? `Stream: ${presetText(preset)}` : ""}
        </p>
      )}
      <ClipboardSyncRow />
      {(note || audioError || audioNote || stayAwake.note || quiet.note || (clipboardSync && clipboardStatus)) && (
        <p data-scrcpy-note className="max-w-lg truncate text-center text-meta text-[var(--pc-muted)]">
          {note || audioError || audioNote || stayAwake.note || quiet.note || clipboardStatus}
        </p>
      )}
    </div>
  );
}

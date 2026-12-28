"use client";

import { agentWsProtocols } from "@/lib/api/auth";
import { useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { Toggle } from "@/components/ui/toggle";
import { useDesk } from "@/components/adboard/desk/desk-context";
import { ResizePhonesDialog } from "@/components/adboard/resize-phones-dialog";
import { canAdminister } from "@/lib/access/access-core";
import { PHONE_SIZES, resizeTargets } from "@/lib/devices/display-size";
import {
  eventsWsUrlAsync,
  postClipboard,
  pullClipboard,
} from "@/lib/scrcpy/client";
import {
  CUSTOM_DEFAULTS,
  CUSTOM_LIMITS,
  QUALITY_HINTS,
  firstError,
  useScrcpyOptions,
} from "@/hooks/use-scrcpy-options";
import { useStayAwake } from "@/hooks/use-stay-awake";
import { useQuietMode } from "@/hooks/use-quiet-mode";
import { QuietRepeat } from "@/components/adboard/quiet-repeat";
import { Moon } from "lucide-react";
import { useStoredFlag } from "@/hooks/use-stored-flag";
import { CLIPBOARD_SYNC_KEY, useClipboardSyncStatus } from "@/hooks/use-clipboard-sync";
import { SettingReset } from "@/components/ui/setting-reset";
import { SwitchRow } from "@/components/ui/switch";
import { TouchHint } from "@/components/ui/touch-hint";

const SIZE_KEY = "adboard-display-size";

export function ScrcpyOptions({
  targetIds,
  serial,
  disabled,
  align = "center",
  settings = false,
}: {
  targetIds: string[];
  serial: string | null;
  disabled?: boolean;
  /** `start`: rows fill the column edge to edge (side control dock). */
  align?: "center" | "start";
  /** Settings → Stream: with the Repeat toggle under Quiet mode, and the way back to each default. */
  settings?: boolean;
}) {
  const start = align === "start";
  const { options, apply, note, setNote, audioNote, audioError, defaults } = useScrcpyOptions({
    targetIds,
    serial,
    disabled,
  });
  const [clip, setClip] = useState("");
  const [displaySize, setDisplaySize] = useState(() => {
    try {
      const stored = localStorage.getItem(SIZE_KEY);
      if (stored && PHONE_SIZES.some((item) => item.id === stored)) return stored;
    } catch {
      // private mode
    }
    return "native";
  });
  // A size choice waits here for a yes: it changes every online phone, not only the targets.
  const [pendingSize, setPendingSize] = useState<string | null>(null);
  const pending = PHONE_SIZES.find((item) => item.id === pendingSize);
  const desk = useDesk();
  const resizable = resizeTargets(desk.devices, canAdminister).phones.length > 0;
  const targetDevices = desk.devices.filter((device) => targetIds.includes(device.id));
  const stayAwake = useStayAwake(targetDevices);
  const quiet = useQuietMode();
  const [clipboardSync, setClipboardSync] = useStoredFlag(CLIPBOARD_SYNC_KEY, false);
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
    void apply(next);
  };

  useEffect(() => {
    if (!serial) return;
    let closed = false;
    let socket: WebSocket | null = null;
    const connect = () => {
      if (closed) return;
      void eventsWsUrlAsync()
        .then((url) => {
          if (closed) return;
          socket = new WebSocket(url, agentWsProtocols());
          socket.onmessage = (event) => {
            try {
              const msg = JSON.parse(String(event.data)) as {
                type?: string;
                serial?: string;
                text?: string;
              };
              if (
                msg.type === "clipboard" &&
                msg.serial === serial &&
                typeof msg.text === "string"
              ) {
                setClip(msg.text);
              }
            } catch {
              // ignore
            }
          };
          socket.onclose = () => {
            if (!closed) setTimeout(connect, 2000);
          };
        })
        .catch(() => {
          if (!closed) setTimeout(connect, 2000);
        });
    };
    connect();
    return () => {
      closed = true;
      socket?.close();
    };
  }, [serial]);

  const sendToPhone = async (paste: boolean) => {
    let text = clip;
    if (!text && navigator.clipboard?.readText) {
      try {
        text = await navigator.clipboard.readText();
        setClip(text);
      } catch {
        text = "";
      }
    }
    if (!text) {
      setNote("Type the text to send, or allow clipboard read.");
      return;
    }
    try {
      const result = await postClipboard(targetIds, text, paste);
      const error = firstError(result.results);
      setNote(error || (paste ? "Pasted on the phone." : "Copied to the phone clipboard."));
    } catch (err) {
      setNote(err instanceof Error ? err.message : "Clipboard send failed");
    }
  };

  const takeFromPhone = async () => {
    const id = targetIds[0];
    if (!id) return;
    try {
      const result = await pullClipboard([id]);
      const row = result.results[0];
      if (!row?.ok) {
        setNote(row?.error || "Could not read the phone clipboard.");
        return;
      }
      const text = row.output ?? "";
      setClip(text);
      if (navigator.clipboard?.writeText) {
        try {
          await navigator.clipboard.writeText(text);
        } catch {
          // The field still holds the text when the page is not a secure context.
        }
      }
      setNote(text ? "Copied from the phone." : "Phone clipboard is empty.");
    } catch (err) {
      setNote(err instanceof Error ? err.message : "Clipboard read failed");
    }
  };

  return (
    <div className={cn("flex w-full shrink-0 flex-col gap-1", start ? "items-stretch" : "items-center")} data-scrcpy-options data-align={align}>
      {pending && (
        <ResizePhonesDialog
          scope="all"
          devices={desk.devices}
          size={pending}
          onClose={() => setPendingSize(null)}
          onDone={({ changed, note: said }) => {
            clearNotes();
            setNote(said);
            // The choice is remembered only if at least one phone took it.
            if (!changed) return;
            setDisplaySize(pending.id);
            try {
              localStorage.setItem(SIZE_KEY, pending.id);
            } catch {
              // private mode
            }
          }}
        />
      )}
      <div
        className={cn(
          "flex w-full items-center gap-1.5",
          start
            ? "flex-wrap justify-start [&>*]:flex-1 [&>*]:basis-auto"
            : "flex-wrap justify-start",
        )}
      >
        <label className="flex h-11 shrink-0 items-center gap-1.5 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)]/70 px-2">
 <span className="hidden text-meta text-[var(--pc-muted)] lg:inline">
            Quality
          </span>
          <select
            aria-label="Stream quality"
            data-scrcpy-quality
            disabled={disabled}
            value={options.quality}
            onChange={(event) => {
              change({ ...options, quality: event.target.value });
            }}
            className="h-8 bg-transparent text-xs text-[var(--pc-ink)] outline-none"
          >
            <option value="low">Low</option>
            <option value="balanced">Balanced</option>
            <option value="high">High</option>
            <option value="original">Original</option>
            <option value="custom">Custom</option>
          </select>
        </label>
        <label
          className="flex h-11 shrink-0 items-center gap-1.5 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)]/70 px-2"
          title="H.265 uses less bandwidth at the same quality. A browser that cannot decode it gets it converted to H.264 on the ADBoard computer"
        >
          <span className="hidden text-meta text-[var(--pc-muted)] lg:inline">Video</span>
          <select
            aria-label="Video codec of the phones"
            data-scrcpy-codec
            disabled={disabled}
            value={options.codec ?? "h264"}
            onChange={(event) => change({ ...options, codec: event.target.value === "h265" ? "h265" : "h264" })}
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
          <span className="text-meta text-[var(--pc-muted)]">Size on all phones</span>
          <select
            aria-label="Screen size of all online phones"
            data-display-size
            disabled={!resizable}
            value={displaySize}
            onChange={(event) => {
              if (event.target.value !== displaySize) setPendingSize(event.target.value);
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
          onPressedChange={(on) => change({ ...options, audio: on })}
          disabled={disabled}
          aria-label="Audio forwarding"
          data-scrcpy-audio
          size="md"
        >
          Audio
        </Toggle>
        <Toggle
          pressed={options.screenOff}
          onPressedChange={(on) => change({ ...options, screenOff: on })}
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
        {settings && <QuietRepeat />}
        <div className={start ? "grid w-full grid-cols-2 gap-1.5 [&>input]:col-span-2 [&>input]:min-w-0" : "max-lg:hidden lg:flex lg:w-full lg:items-center lg:gap-1.5"}>
          <input
            aria-label="Clipboard"
            data-scrcpy-clipboard
            value={clip}
            disabled={disabled}
            placeholder="Clipboard"
            onChange={(event) => setClip(event.target.value)}
            className="h-11 min-w-[8rem] flex-1 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)]/70 px-3 text-xs text-[var(--pc-ink)] outline-none placeholder:text-[var(--pc-muted)]"
          />
          <Button
            type="button"
            variant="ghost"
            disabled={disabled}
            data-scrcpy-to-phone
            onClick={() => void sendToPhone(true)}
            className="h-11 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)] px-3 text-xs"
          >
            To phone
          </Button>
          <Button
            type="button"
            variant="ghost"
            disabled={disabled}
            data-scrcpy-from-phone
            onClick={() => void takeFromPhone()}
            className="h-11 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)] px-3 text-xs"
          >
            From phone
          </Button>
        </div>
      </div>
      {custom ? (
        <CustomQualityFields
          disabled={disabled}
          maxSize={options.maxSize ?? CUSTOM_DEFAULTS.maxSize}
          videoBitRate={options.videoBitRate ?? CUSTOM_DEFAULTS.videoBitRate}
          maxFps={options.maxFps ?? CUSTOM_DEFAULTS.maxFps}
          onApply={(values) => change({ ...options, ...values })}
        />
      ) : (
        <p data-scrcpy-quality-hint className={cn("text-meta text-[var(--pc-muted)]", start && "px-0.5")}>
          {QUALITY_HINTS[options.quality] ?? ""}
        </p>
      )}
      {settings && (
        <div className="flex w-full flex-col">
          <SettingReset
            changed={options.quality !== defaults.quality}
            name="Quality"
            to="Balanced"
            onReset={() => change({ ...defaults, audio: options.audio, screenOff: options.screenOff, codec: options.codec })}
          />
          <SettingReset changed={(options.codec ?? "h264") !== "h264"} name="Video codec" to="H.264" onReset={() => change({ ...options, codec: "h264" })} />
          <SettingReset changed={options.audio !== defaults.audio} name="Audio" to="off" onReset={() => change({ ...options, audio: defaults.audio })} />
          <SettingReset
            changed={options.screenOff !== defaults.screenOff}
            name="Screen off"
            to="off: the phone's own screen stays on"
            onReset={() => change({ ...options, screenOff: defaults.screenOff })}
          />
        </div>
      )}
      <div className="w-full" data-scrcpy-clipboard-sync-row>
        <SwitchRow
          label="Sync clipboard"
          description="Phone copies land on this PC; Ctrl/Cmd+V pastes this PC's clipboard on the target phones"
          checked={clipboardSync}
          onChange={(event) => setClipboardSync(event.target.checked)}
          data-scrcpy-clipboard-sync
        />
      </div>
      {(note || audioError || audioNote || stayAwake.note || quiet.note || (clipboardSync && clipboardStatus)) && (
        <p data-scrcpy-note className="max-w-lg truncate text-center text-meta text-[var(--pc-muted)]">
          {note || audioError || audioNote || stayAwake.note || quiet.note || clipboardStatus}
        </p>
      )}
    </div>
  );
}

/** Custom quality: max size / bitrate / FPS, applied together. */
function CustomQualityFields({
  disabled,
  maxSize,
  videoBitRate,
  maxFps,
  onApply,
}: {
  disabled?: boolean;
  maxSize: number;
  videoBitRate: number;
  maxFps: number;
  onApply: (values: { maxSize: number; videoBitRate: number; maxFps: number }) => void;
}) {
  const [size, setSize] = useState(String(maxSize));
  const [mbps, setMbps] = useState(String(videoBitRate / 1_000_000));
  const [fps, setFps] = useState(String(maxFps));
  const clamp = (value: string, min: number, max: number, fallback: number) => {
    const n = Number(value);
    return Number.isFinite(n) ? Math.min(max, Math.max(min, n)) : fallback;
  };
  const submit = () => {
    const next = {
      maxSize: Math.round(clamp(size, CUSTOM_LIMITS.maxSize.min, CUSTOM_LIMITS.maxSize.max, maxSize)),
      videoBitRate: Math.round(
        clamp(mbps, CUSTOM_LIMITS.bitRateMbps.min, CUSTOM_LIMITS.bitRateMbps.max, videoBitRate / 1_000_000) * 1_000_000,
      ),
      maxFps: Math.round(clamp(fps, CUSTOM_LIMITS.maxFps.min, CUSTOM_LIMITS.maxFps.max, maxFps)),
    };
    setSize(String(next.maxSize));
    setMbps(String(next.videoBitRate / 1_000_000));
    setFps(String(next.maxFps));
    onApply(next);
  };
  const field = "h-9 w-20 rounded-lg border border-[var(--pc-line)] bg-[var(--pc-panel)]/70 px-2 text-xs text-[var(--pc-ink)] outline-none";
  return (
    <form
      // Out-of-range values are clamped on Apply rather than blocked.
      noValidate
      data-scrcpy-custom
      className="flex flex-wrap items-end justify-center gap-2"
      onSubmit={(event) => {
        event.preventDefault();
        submit();
      }}
    >
 <label className="flex flex-col gap-0.5 text-meta text-[var(--pc-muted)]">
        Max size px
        <input
          type="number"
          inputMode="numeric"
          min={CUSTOM_LIMITS.maxSize.min}
          max={CUSTOM_LIMITS.maxSize.max}
          step={1}
          value={size}
          disabled={disabled}
          onChange={(event) => setSize(event.target.value)}
          aria-label="Max size in pixels (0 = native)"
          title="Longest side in pixels; 0 keeps the phone's native size"
          data-scrcpy-custom-size
          className={field}
        />
        <TouchHint>0 keeps its own size</TouchHint>
      </label>
 <label className="flex flex-col gap-0.5 text-meta text-[var(--pc-muted)]">
        Bitrate Mbps
        <input
          type="number"
          inputMode="decimal"
          min={CUSTOM_LIMITS.bitRateMbps.min}
          max={CUSTOM_LIMITS.bitRateMbps.max}
          step={0.25}
          value={mbps}
          disabled={disabled}
          onChange={(event) => setMbps(event.target.value)}
          aria-label="Bitrate in megabits per second"
          data-scrcpy-custom-bitrate
          className={field}
        />
      </label>
 <label className="flex flex-col gap-0.5 text-meta text-[var(--pc-muted)]">
        FPS
        <input
          type="number"
          inputMode="numeric"
          min={CUSTOM_LIMITS.maxFps.min}
          max={CUSTOM_LIMITS.maxFps.max}
          step={1}
          value={fps}
          disabled={disabled}
          onChange={(event) => setFps(event.target.value)}
          aria-label="Frames per second"
          data-scrcpy-custom-fps
          className={field}
        />
      </label>
      <button type="submit" disabled={disabled} className="pc-toggle pc-toggle-sm" data-scrcpy-custom-apply>
        Apply
      </button>
    </form>
  );
}

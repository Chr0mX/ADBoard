"use client";

import { ArrowLeft, Pin } from "lucide-react";
import type { PinModel, StreamModel, ToolItem, ToolsView } from "@/components/adboard/floating/tools-model";
import { DESK_SECTIONS } from "@/components/adboard/desk/desk-context";
import { SCRCPY_QUALITIES } from "@/lib/scrcpy/stream-settings";
import { TASKBAR_TOOL_LABELS } from "@/lib/ui/taskbar-pins";
import { TOOL_CAPTIONS } from "@/lib/ui/tools-layout";
import { ChoiceGroup } from "@/components/ui/choice-group";
import { cn } from "@/lib/utils";

/** A tool as a key (icon over caption) or a list row. In pin mode it only pins. */
export function ToolKey({
  item,
  row = false,
  pin,
  onRan,
}: {
  item: ToolItem;
  row?: boolean;
  pin: PinModel;
  onRan?: (item: ToolItem) => void;
}) {
  const className = cn("pc-key", row && "pc-key-row");
  const body = (
    <>
      {item.icon}
      <span>{TOOL_CAPTIONS[item.id]}</span>
    </>
  );
  if (pin.editing) {
    const pinned = pin.pins.includes(item.id);
    return (
      <button
        type="button"
        className={className}
        data-pin-mode=""
        data-taskbar-pin={item.id}
        aria-pressed={pinned}
        aria-label={`${pinned ? "Unpin" : "Pin"} ${TASKBAR_TOOL_LABELS[item.id]}`}
        disabled={!pinned && pin.atLimit}
        onClick={() => pin.toggle(item.id)}
      >
        {body}
        <Pin aria-hidden className="pc-key-pin" />
      </button>
    );
  }
  const file = item.file;
  if (file) {
    return (
      <label className={className} data-taskbar-pin={item.id} aria-disabled={item.disabled || undefined}>
        {body}
        <input
          type="file"
          accept={file.accept}
          aria-label={item.label}
          className="sr-only"
          disabled={item.disabled}
          onChange={(event) => {
            const picked = event.target.files?.[0];
            event.target.value = "";
            if (picked) file.onPick(picked);
          }}
        />
      </label>
    );
  }
  return (
    <button
      type="button"
      className={className}
      data-taskbar-pin={item.id}
      data-tone={item.warn ? "warn" : undefined}
      aria-label={item.label}
      aria-pressed={item.pressed}
      aria-expanded={item.expanded}
      aria-haspopup={item.menu ? "menu" : undefined}
      title={item.title}
      disabled={item.disabled}
      {...item.data}
      onClick={(event) => {
        item.run?.(event.currentTarget);
        onRan?.(item);
      }}
    >
      {body}
    </button>
  );
}

const QUALITY_LABELS: Record<(typeof SCRCPY_QUALITIES)[number], string> = {
  low: "Low",
  balanced: "Balanced",
  high: "High",
  original: "Original",
  custom: "Custom",
};

export function QualityPicker({ stream, list = false }: { stream: StreamModel; list?: boolean }) {
  return (
    // Each change restarts the picture on the phones, so the arrows only move: Space or Enter chooses.
    <ChoiceGroup
      label="Stream resolution, bitrate and FPS"
      confirm
      data-size="sm"
      data-scrcpy-quality={stream.quality}
      className={cn("pc-segmented", list ? "flex-col" : "flex-nowrap")}
    >
      {SCRCPY_QUALITIES.map((quality) => (
        <button
          key={quality}
          type="button"
          role="radio"
          aria-checked={stream.quality === quality}
          disabled={stream.offline}
          className={cn("pc-segment", list && "justify-start")}
          onClick={() => stream.setQuality(quality)}
        >
          {QUALITY_LABELS[quality]}
        </button>
      ))}
    </ChoiceGroup>
  );
}

/** The last note about the stream, or the Custom values with a way to change them. */
export function StreamReadout({ stream }: { stream: StreamModel }) {
  if (stream.message) {
    return (
      <p data-scrcpy-note role="status" className="line-clamp-2 px-1 text-meta text-[var(--pc-muted)]">
        {stream.message}
      </p>
    );
  }
  const custom = stream.custom;
  if (!custom) return null;
  return (
    <div data-scrcpy-note className="pc-readout">
      {custom.maxSize ? (
        <span>
          <b>{custom.maxSize}</b> px
        </span>
      ) : (
        <span>
          <b>phone&apos;s</b> size
        </span>
      )}
      <span>
        <b>{custom.mbps}</b> Mbps
      </span>
      <span>
        <b>{custom.fps}</b> fps
      </span>
      <button type="button" className="pc-readout-edit pc-hit-area" aria-label="Edit custom stream settings in Settings" onClick={stream.editInSettings}>
        Edit
      </button>
    </div>
  );
}

/** What pin mode is for, how many are pinned, and Reset. */
export function PinSummary({ pin, long = false }: { pin: PinModel; long?: boolean }) {
  return (
    <div className="pc-pin-summary">
      <p>
        <b>{pin.pins.length}</b> of {pin.max} {long ? "on your bottom bar. Tap to add or remove." : "pinned"}
      </p>
      <button type="button" className="pc-hit-area" aria-label="Reset taskbar pins" data-taskbar-reset onClick={pin.reset}>
        Reset
      </button>
    </div>
  );
}

/** The app's other pages (the Manage key). */
export function PageList({ pages, columns }: { pages: ToolsView["pages"]; columns: string }) {
  return (
    <div data-desk-menu className="flex flex-col gap-1">
      <button type="button" className="pc-key pc-key-row self-start" onClick={() => pages.setOpen(false)}>
        <ArrowLeft className="size-[1.125rem]" />
        <span>Back</span>
      </button>
      <div className={cn("grid gap-1", columns)}>
        {DESK_SECTIONS.filter((item) => item.id !== "control").map((item) => (
          <button key={item.id} type="button" className="pc-key pc-key-row" onClick={() => pages.go(item.id)}>
            <span>{item.label}</span>
          </button>
        ))}
      </div>
    </div>
  );
}

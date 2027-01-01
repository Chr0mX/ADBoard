"use client";

import {
  Check,
  ChevronRight,
  CircleDot,
  Coffee,
  Eye,
  MonitorOff,
  PanelBottom,
  Pin,
  SlidersHorizontal,
  Smartphone,
  Volume2,
  VolumeX,
  type LucideIcon,
} from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { SwitchRow } from "@/components/ui/switch";
import { ForcePortraitControl, RotateHint } from "@/components/adboard/force-portrait";
import type { ToolItem, ToolsView } from "@/components/adboard/floating/tools-model";
import { PageList, PinSummary, QualityPicker, StreamReadout, ToolKey } from "@/components/adboard/floating/tools-parts";
import { useMovable } from "@/components/adboard/floating/use-movable";
import { useToolsBand } from "@/components/adboard/floating/use-tools-band";
import { TOOL_GROUP_ORDER, fitBand } from "@/lib/ui/tools-layout";

type Group = "stream" | "view" | "capture" | "device";

const GROUPS: ReadonlyArray<{ id: Group; label: string; Icon: LucideIcon }> = [
  { id: "stream", label: "Stream", Icon: SlidersHorizontal },
  { id: "view", label: "View", Icon: Eye },
  { id: "capture", label: "Capture", Icon: CircleDot },
  { id: "device", label: "Device", Icon: Smartphone },
];

/** The rail's drawn width, for keeping it off page chrome at that edge. */
const RAIL_WIDTH = 52;
/** How far below the safe area the rail starts when nothing is in the way. */
const RAIL_DROP = 88;

interface Place {
  top: number;
  maxHeight: number | null;
}
const samePlace = (a: Place | null, b: Place) => a !== null && a.top === b.top && a.maxHeight === b.maxHeight;

/** Tools as a narrow rail on the right edge. Each group opens its list beside it. */
export function ToolsRail({ view }: { view: ToolsView }) {
  const { tools, stream, pin, pages } = view;
  const [chosen, setGroup] = useState<Group | null>(null);
  // An iPhone has no stream options: its rail has no Stream, also when that list was open for the phone before.
  const groups = stream.available ? GROUPS : GROUPS.filter((entry) => entry.id !== "stream");
  const group = groups.some((entry) => entry.id === chosen) ? chosen : null;
  const band = useToolsBand(RAIL_WIDTH);
  const railRef = useRef<HTMLElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const itemRefs = useRef<Partial<Record<Group, HTMLButtonElement | null>>>({});
  const [railPlace, setRailPlace] = useState<Place | null>(null);
  const [listPlace, setListPlace] = useState<Place | null>(null);
  // An open list hangs beside its item, so it closes when the rail starts to move.
  const movable = useMovable("rail", band, railRef, () => setGroup(null));
  const { preferredTop, version } = movable;

  useLayoutEffect(() => {
    const rail = railRef.current;
    if (!rail || !band) return;
    const next = fitBand({
      preferredTop: preferredTop(band.top + RAIL_DROP, rail.scrollHeight),
      height: rail.scrollHeight,
      top: band.top,
      bottom: band.bottom,
      blocked: band.blocked,
    });
    setRailPlace((now) => (samePlace(now, next) ? now : next));
    // `version` stands for what `preferredTop` answers.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [band, version]);

  // A list lines up with its rail item and moves up rather than run under the bottom bar.
  // Its contents change height with pin mode, the page list and stream notes, so they are watched.
  useLayoutEffect(() => {
    const list = listRef.current;
    const content = contentRef.current;
    const item = group ? itemRefs.current[group] : null;
    if (!list || !content || !item || !band) return;
    const place = () => {
      const next = fitBand({
        preferredTop: Math.round(item.getBoundingClientRect().top),
        height: list.scrollHeight + 2,
        top: band.top,
        bottom: band.bottom,
      });
      setListPlace((now) => (samePlace(now, next) ? now : next));
    };
    place();
    const observer = new ResizeObserver(place);
    observer.observe(content);
    return () => observer.disconnect();
  }, [group, band]);

  // A press elsewhere, or Escape, closes the list. The press still reaches the phone.
  useEffect(() => {
    if (!group) return;
    const onPress = (event: PointerEvent) => {
      const target = event.target as Element;
      if (target.closest("[data-tools-layout='rail'], [data-tools-list], [data-quick-actions-menu]")) return;
      setGroup(null);
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      setGroup(null);
      itemRefs.current[group]?.focus();
    };
    document.addEventListener("pointerdown", onPress, true);
    window.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("pointerdown", onPress, true);
      window.removeEventListener("keydown", onKey);
    };
  }, [group]);

  const open = (next: Group | null) => {
    pages.setOpen(false);
    setListPlace(null);
    setGroup(next);
  };
  const togglePinMode = () => {
    const editing = !pin.editing;
    pin.setEditing(editing);
    // Show something to pin straight away; Stream holds nothing pinnable.
    open(editing ? (group && group !== "stream" ? group : "view") : null);
  };
  const ran = (item: ToolItem) => {
    if (item.opensSurface) setGroup(null);
  };

  const keys = (ids: ReadonlyArray<(typeof TOOL_GROUP_ORDER)["view"][number]>, columns: string) => (
    <div className={columns}>
      {ids.map((id) => {
        const item = tools[id];
        return item ? <ToolKey key={id} item={item} row pin={pin} onRan={ran} /> : null;
      })}
    </div>
  );

  const streamRow = (label: string, icon: ReactNode) => (
    <span className="flex items-center gap-2">
      {icon}
      {label}
    </span>
  );

  let list: ReactNode = null;
  if (group === "stream") {
    list = (
      <div data-scrcpy-options-float className="flex w-52 flex-col gap-1">
        <p className="px-2 pt-1 text-xs font-semibold text-[var(--pc-ink)]">Stream resolution</p>
        <QualityPicker stream={stream} list />
        <StreamReadout stream={stream} />
        <div className="border-t border-[var(--pc-line)]" />
        <SwitchRow
          label={streamRow("Audio", stream.audio.on ? <Volume2 className="size-4" /> : <VolumeX className="size-4" />)}
          checked={stream.audio.on}
          disabled={stream.audio.disabled}
          onChange={(event) => stream.audio.set(event.target.checked)}
          data-scrcpy-audio
        />
        <SwitchRow
          label={streamRow("Screen off", <MonitorOff className="size-4" />)}
          checked={stream.screenOff.on}
          disabled={stream.screenOff.disabled}
          onChange={(event) => stream.screenOff.set(event.target.checked)}
          data-scrcpy-screen
        />
        <SwitchRow
          label={streamRow("Stay awake", <Coffee className="size-4" />)}
          description="Keeps the phone awake while connected"
          checked={stream.stayAwake.on}
          disabled={stream.stayAwake.disabled}
          onChange={(event) => stream.stayAwake.set(event.target.checked)}
          data-scrcpy-stay-awake
        />
        <ForcePortraitControl portrait={view.portrait} disabled={stream.offline} look="switches" icon />
      </div>
    );
  } else if (group === "view" && pages.open) {
    list = (
      <div className="w-60">
        <PageList pages={pages} columns="grid-cols-2" />
      </div>
    );
  } else if (group === "view") {
    list = (
      <div className="w-60">
        {keys(TOOL_GROUP_ORDER.view, "grid grid-cols-2 gap-0.5")}
        {tools.rotate && <RotateHint ids={view.targetIds} className="px-2 py-1" />}
      </div>
    );
  } else if (group === "capture") {
    list = keys(TOOL_GROUP_ORDER.capture, "flex w-40 flex-col gap-0.5");
  } else if (group === "device") {
    list = keys(TOOL_GROUP_ORDER.device, "grid w-60 grid-cols-2 gap-0.5");
  }

  // Both are placed in viewport coordinates, so they hang straight off the floating layer.
  return (
    <>
      <nav
        ref={railRef}
        aria-label="Tools"
        className="pc-rail pc-tools-surface pointer-events-auto"
        data-control-panel-float
        data-floating-panel="controls"
        data-tools-layout="rail"
        style={{
          top: railPlace?.top,
          maxHeight: railPlace?.maxHeight ?? undefined,
          visibility: railPlace ? undefined : "hidden",
        }}
      >
        <div
          role="slider"
          tabIndex={0}
          aria-label="Move the tools up or down"
          aria-orientation="vertical"
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={movable.percent ?? 0}
          aria-valuetext={movable.percent === null ? "At their usual place" : `${movable.percent}% down`}
          title="Drag up or down, or use the arrow keys"
          className="pc-rail-grip"
          data-tools-move
          {...movable.handlers}
        />
        {groups.map(({ id, label, Icon }) => (
          <button
            key={id}
            ref={(element) => {
              itemRefs.current[id] = element;
            }}
            type="button"
            className="pc-rail-item"
            data-tools-group={id}
            aria-expanded={group === id}
            disabled={pin.editing && id === "stream"}
            onClick={() => open(group === id ? null : id)}
          >
            <Icon className="size-5" aria-hidden />
            <span>{label}</span>
          </button>
        ))}
        <button
          type="button"
          className="pc-rail-item"
          data-taskbar-customize
          aria-pressed={pin.editing}
          aria-label={pin.editing ? "Done customizing the taskbar" : "Pin tools to the taskbar"}
          onClick={togglePinMode}
        >
          {pin.editing ? <Check className="size-5" aria-hidden /> : <Pin className="size-5" aria-hidden />}
          <span>{pin.editing ? "Done" : "Pin"}</span>
        </button>
        <button
          type="button"
          className="pc-rail-item"
          data-tools-layout-switch
          aria-label="Switch to the bottom panel"
          onClick={view.switchLayout}
        >
          <PanelBottom className="size-5" aria-hidden />
          <span>Bottom</span>
        </button>
        <button type="button" className="pc-rail-item pc-rail-hide" aria-label="Hide tools" onClick={view.hide}>
          <ChevronRight className="size-5" aria-hidden />
        </button>
      </nav>
      {group && (
        <div
          ref={listRef}
          role="dialog"
          aria-label={GROUPS.find((entry) => entry.id === group)?.label}
          className="pc-flyout pc-tools-surface pointer-events-auto"
          data-tools-list={group}
          data-taskbar-edit={pin.editing ? "1" : "0"}
          style={{
            top: listPlace?.top,
            maxHeight: listPlace?.maxHeight ?? undefined,
            visibility: listPlace ? undefined : "hidden",
          }}
        >
          <div ref={contentRef}>
            {list}
            {pin.editing && <PinSummary pin={pin} />}
          </div>
        </div>
      )}
    </>
  );
}

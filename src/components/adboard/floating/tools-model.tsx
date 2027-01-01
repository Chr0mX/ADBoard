"use client";

import type { PopOutModel } from "@/components/adboard/pop-out";
import type { ForcePortraitModel } from "@/hooks/use-force-portrait";
import type { ReactNode } from "react";
import {
  Circle,
  EllipsisVertical,
  Expand,
  Info,
  Keyboard,
  LayoutGrid,
  Moon,
  Mouse,
  MousePointer2,
  PanelsTopLeft,
  PictureInPicture2,
  Play,
  RefreshCw,
  RotateCcw,
  RotateCwSquare,
  Shrink,
  Smartphone,
  Zap,
} from "lucide-react";
import { StatsBarsIcon } from "@/components/adboard/stats-bars-icon";
import type { DeskSection } from "@/components/adboard/desk/desk-context";
import type { MobileStatsMode } from "@/lib/ui/mobile-stats-mode";
import type { TaskbarToolId } from "@/lib/ui/taskbar-pins";
import { cn } from "@/lib/utils";

/** One tool as both layouts draw it. */
export interface ToolItem {
  id: TaskbarToolId;
  /** Accessible name. */
  label: string;
  icon: ReactNode;
  /** Set only on tools that stay on or off. */
  pressed?: boolean;
  disabled: boolean;
  /** Recording is a warning, not the accent. */
  warn?: boolean;
  menu?: boolean;
  expanded?: boolean;
  title?: string;
  /** Opens a sheet or dialog of its own, so the rail closes its list. */
  opensSurface?: boolean;
  data?: Record<`data-${string}`, string | undefined>;
  /** A file picker instead of a button. */
  file?: { accept: string; onPick: (file: File) => void };
  run?: (anchor: HTMLElement) => void;
}

export type ToolItems = Partial<Record<TaskbarToolId, ToolItem>>;

export interface ToolHandlers {
  offline: boolean;
  keyboardOn: boolean;
  mouseOn: boolean;
  recording: boolean;
  replaying: boolean;
  refreshing: boolean;
  installing: boolean;
  gridView: boolean;
  statsMode: MobileStatsMode;
  onKeyboardChange: (on: boolean) => void;
  onMouseChange: (on: boolean) => void;
  onRecordToggle: () => void;
  onReplay: () => void;
  onRefresh: () => void;
  onInstallFile?: (file: File) => void;
  onToggleGrid: () => void;
  onStatsModeChange?: (mode: MobileStatsMode) => void;
  onOpenDevices: () => void;
  onOpenMacros?: () => void;
  cursorMode: boolean;
  onCursorModeChange?: (on: boolean) => void;
  onRestart?: () => void;
  onOpenInfo?: () => void;
  onQuickActions?: (anchor: HTMLElement) => void;
  onRotate?: () => void;
  fullscreen: boolean;
  onFullscreen?: () => void;
  popOut?: PopOutModel;
  quiet: { on: boolean; disabled: boolean; toggle: (on: boolean) => void };
  pagesOpen: boolean;
  onPages: (open: boolean) => void;
}

const ICON = "size-[1.125rem] shrink-0";

/** Tools that are not offered here (no handler) are left out. */
export function buildToolItems(h: ToolHandlers): ToolItems {
  const items: ToolItem[] = [
    {
      id: "keyboard",
      label: "Toggle keyboard injection",
      icon: <Keyboard className={ICON} />,
      pressed: h.keyboardOn,
      disabled: false,
      run: () => h.onKeyboardChange(!h.keyboardOn),
    },
    {
      id: "mouse",
      label: "Toggle touch",
      icon: <MousePointer2 className={ICON} />,
      pressed: h.mouseOn,
      disabled: false,
      run: () => h.onMouseChange(!h.mouseOn),
    },
    {
      id: "record",
      label: h.recording ? "Stop recording" : "Record gesture",
      icon: <Circle className={cn(ICON, h.recording && "fill-current")} />,
      pressed: h.recording,
      warn: true,
      disabled: false,
      data: { "data-gesture-record": "" },
      run: h.onRecordToggle,
    },
    {
      id: "replay",
      label: h.replaying ? "Playing gesture" : "Replay gesture",
      icon: <Play className={ICON} />,
      disabled: h.replaying,
      data: { "data-gesture-replay": "" },
      run: h.onReplay,
    },
    {
      id: "refresh",
      label: "Refresh video",
      icon: <RefreshCw className={cn(ICON, h.refreshing && "animate-spin")} />,
      disabled: h.offline || h.refreshing,
      data: { "data-video-refresh": "" },
      run: h.onRefresh,
    },
    {
      id: "grid",
      label: h.gridView ? "Exit grid view" : "Grid view",
      icon: <LayoutGrid className={ICON} />,
      pressed: h.gridView,
      disabled: false,
      data: { "data-grid-view": h.gridView ? "1" : "0" },
      run: h.onToggleGrid,
    },
    {
      id: "stats",
      label: h.statsMode === "show" ? "Stats: shown (tap to hide)" : "Stats: hidden (tap to show)",
      icon: <StatsBarsIcon className={ICON} />,
      pressed: h.statsMode === "show",
      disabled: false,
      data: { "data-stats-mode": h.statsMode },
      run: () => h.onStatsModeChange?.(h.statsMode === "show" ? "hide" : "show"),
    },
    {
      id: "devices",
      label: "Devices",
      icon: <Smartphone className={ICON} />,
      disabled: false,
      opensSurface: true,
      run: h.onOpenDevices,
    },
    {
      id: "desk",
      label: "Manage",
      icon: <PanelsTopLeft className={ICON} />,
      disabled: false,
      expanded: h.pagesOpen,
      run: () => h.onPages(!h.pagesOpen),
    },
    {
      id: "quiet",
      label: "Quiet mode: all screens off and muted",
      title: "Quiet mode: every online phone's screen off and sound muted",
      icon: <Moon className={ICON} />,
      pressed: h.quiet.on,
      disabled: h.quiet.disabled,
      data: { "data-quiet-mode": h.quiet.on ? "1" : "0" },
      run: () => h.quiet.toggle(!h.quiet.on),
    },
  ];
  const { onInstallFile, onCursorModeChange, onRestart, onOpenInfo, onQuickActions, onRotate, onFullscreen, popOut, onOpenMacros } = h;
  if (onInstallFile) {
    items.push({
      id: "apk",
      label: "Install APK",
      icon: <b className="text-meta font-bold leading-[1.125rem]">APK</b>,
      disabled: h.offline || h.installing,
      file: { accept: ".apk,application/vnd.android.package-archive", onPick: onInstallFile },
    });
  }
  if (onCursorModeChange) {
    items.push({
      id: "cursor",
      label: "Cursor mode",
      icon: <Mouse className={ICON} />,
      pressed: h.cursorMode,
      disabled: false,
      data: { "data-cursor-mode": h.cursorMode ? "1" : "0" },
      run: () => onCursorModeChange(!h.cursorMode),
    });
  }
  if (onRestart) {
    items.push({
      id: "restart",
      label: "Restart device",
      icon: <RotateCcw className={ICON} />,
      disabled: h.offline,
      data: { "data-device-restart": "" },
      run: onRestart,
    });
  }
  if (onOpenInfo) {
    items.push({
      id: "info",
      label: "Device information",
      icon: <Info className={ICON} />,
      disabled: false,
      opensSurface: true,
      data: { "data-device-info-open": "" },
      run: onOpenInfo,
    });
  }
  if (onQuickActions) {
    items.push({
      id: "quick",
      label: "Device actions",
      icon: <EllipsisVertical className={ICON} />,
      menu: true,
      disabled: h.offline,
      data: { "data-open-quick-actions": "" },
      // The menu places itself against this key, so the key has to stay.
      run: onQuickActions,
    });
  }
  if (onRotate) {
    items.push({
      id: "rotate",
      label: "Rotate phone",
      icon: <RotateCwSquare className={ICON} />,
      disabled: h.offline,
      data: { "data-device-rotate": "" },
      run: onRotate,
    });
  }
  if (onFullscreen) {
    items.push({
      id: "fullscreen",
      label: h.fullscreen ? "Exit fullscreen" : "Fullscreen",
      icon: h.fullscreen ? <Shrink className={ICON} /> : <Expand className={ICON} />,
      pressed: h.fullscreen,
      disabled: false,
      data: { "data-fullscreen-toggle": "" },
      run: onFullscreen,
    });
  }
  if (popOut) {
    items.push({
      id: "pip",
      label: popOut.label,
      icon: <PictureInPicture2 className={ICON} />,
      pressed: popOut.active,
      disabled: popOut.disabled,
      data: { "data-pip-toggle": "" },
      run: popOut.toggle,
    });
  }
  if (onOpenMacros) {
    items.push({
      id: "macro",
      label: "Macro",
      icon: <Zap className={ICON} />,
      disabled: false,
      opensSurface: true,
      data: { "data-open-macros": "" },
      run: onOpenMacros,
    });
  }
  return Object.fromEntries(items.map((item) => [item.id, item]));
}

export interface PinModel {
  editing: boolean;
  pins: readonly TaskbarToolId[];
  max: number;
  atLimit: boolean;
  setEditing: (on: boolean) => void;
  toggle: (id: TaskbarToolId) => void;
  reset: () => void;
}

interface SwitchModel {
  on: boolean;
  disabled: boolean;
  set: (on: boolean) => void;
}

export interface StreamModel {
  /** Off for an iPhone: then only Quiet is offered, which is about every Android phone. */
  available: boolean;
  quality: string;
  setQuality: (quality: string) => void;
  offline: boolean;
  /** Set while the quality is Custom. */
  custom: { maxSize: number; mbps: number; fps: number } | null;
  /** A note or error from the last change. It takes the custom values' place. */
  message: string | null;
  audio: SwitchModel;
  screenOff: SwitchModel;
  stayAwake: SwitchModel;
  quiet: SwitchModel;
  editInSettings: () => void;
}

export interface ToolsView {
  tools: ToolItems;
  stream: StreamModel;
  portrait: ForcePortraitModel;
  /** The phones Rotate turns. */
  targetIds: readonly string[];
  pin: PinModel;
  pages: { open: boolean; setOpen: (open: boolean) => void; go: (section: DeskSection) => void };
  hide: () => void;
  switchLayout: () => void;
}

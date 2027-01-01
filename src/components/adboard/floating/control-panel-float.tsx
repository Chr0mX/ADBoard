"use client";

import type { PopOutModel } from "@/components/adboard/pop-out";
import { useCallback, useEffect, useState } from "react";
import { useForcePortrait } from "@/hooks/use-force-portrait";
import { useStayAwake } from "@/hooks/use-stay-awake";
import { useQuietMode } from "@/hooks/use-quiet-mode";
import { useScrcpyOptions } from "@/hooks/use-scrcpy-options";
import { useStoredString } from "@/hooks/use-stored-flag";
import { useTaskbarPins } from "@/hooks/use-taskbar-pins";
import { useToolsLayout, useToolsOpen } from "@/hooks/use-tools-layout";
import { useDeskOptional } from "@/components/adboard/desk/desk-context";
import type { DeskSection } from "@/components/adboard/desk/desk-context";
import { MINIMIZE_FLOATS_EVENT } from "@/components/adboard/device-actions";
import { ToolsConsole } from "@/components/adboard/floating/tools-console";
import { buildToolItems, type ToolsView } from "@/components/adboard/floating/tools-model";
import { ToolsRail } from "@/components/adboard/floating/tools-rail";
import { ToolsSideKey } from "@/components/adboard/floating/tools-side-key";
import type { MobileStatsMode } from "@/lib/ui/mobile-stats-mode";
import { SETTINGS_CATEGORY_KEY } from "@/lib/ui/settings-categories";

interface ControlPanelFloatProps {
  offline: boolean;
  serial: string | null;
  targetIds: string[];
  statsMode: MobileStatsMode;
  onStatsModeChange?: (mode: MobileStatsMode) => void;
  gridView?: boolean;
  keyboardOn: boolean;
  mouseOn: boolean;
  recording: boolean;
  replaying: boolean;
  refreshing: boolean;
  installing: boolean;
  /** Off for an iPhone: it has no quality, audio, screen-off or stay-awake setting. */
  streamOptions: boolean;
  onKeyboardChange: (on: boolean) => void;
  onMouseChange: (on: boolean) => void;
  onRecordToggle: () => void;
  onReplay: () => void;
  onRefresh: () => void;
  onInstallFile?: (file: File) => void;
  onOpenDevices: () => void;
  onOpenMacros?: () => void;
  cursorMode?: boolean;
  onCursorModeChange?: (on: boolean) => void;
  onRestart?: () => void;
  onOpenInfo?: () => void;
  onQuickActions?: (anchor: HTMLElement) => void;
  onRotate?: () => void;
  fullscreen?: boolean;
  onFullscreen?: () => void;
  popOut?: PopOutModel;
  onToggleGrid: () => void;
  onOpenDesk: (section: DeskSection) => void;
}

/**
 * The phone's Tools: a rail or a bottom panel (the person picks), or folded to
 * a side key. State that must outlive a fold lives here.
 */
export function ControlPanelFloat({
  offline,
  serial,
  targetIds,
  statsMode,
  onStatsModeChange,
  gridView = false,
  streamOptions,
  cursorMode = false,
  fullscreen = false,
  popOut,
  onOpenDesk,
  ...handlers
}: ControlPanelFloatProps) {
  const [layout, setLayout] = useToolsLayout();
  const [open, setOpen] = useToolsOpen(layout);
  const [pinEditing, setPinEditing] = useState(false);
  const [pagesOpen, setPagesOpen] = useState(false);
  const [, setSettingsCategory] = useStoredString(SETTINGS_CATEGORY_KEY);
  const desk = useDeskOptional();
  const quiet = useQuietMode();
  const targetDevices = (desk?.devices ?? []).filter((d) => targetIds.includes(d.id));
  const stayAwake = useStayAwake(targetDevices);
  const portrait = useForcePortrait(targetDevices);
  const { pins, togglePin, resetPins, atLimit, maxPins } = useTaskbarPins();
  // Called here, not in a layout: phone audio plays from this hook and must survive folding.
  const { options, apply, note, setNote, audioNote, audioError } = useScrcpyOptions({
    targetIds,
    serial,
    disabled: offline,
  });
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
  const setQuiet = (on: boolean) => {
    clearNotes();
    quiet.toggle(on);
  };

  const hide = useCallback(() => {
    setOpen(false);
    setPinEditing(false);
    setPagesOpen(false);
  }, [setOpen, setPinEditing, setPagesOpen]);
  // The bottom bar's Minimize button.
  useEffect(() => {
    window.addEventListener(MINIMIZE_FLOATS_EVENT, hide);
    return () => window.removeEventListener(MINIMIZE_FLOATS_EVENT, hide);
  }, [hide]);

  if (!open) return <ToolsSideKey onOpen={() => setOpen(true)} />;

  const quietDisabled = quiet.busy || !quiet.available;
  const view: ToolsView = {
    tools: buildToolItems({
      ...handlers,
      offline,
      statsMode,
      onStatsModeChange,
      gridView,
      cursorMode,
      fullscreen,
      popOut,
      quiet: { on: quiet.on, disabled: quietDisabled, toggle: setQuiet },
      pagesOpen,
      onPages: setPagesOpen,
    }),
    stream: {
      available: streamOptions,
      quality: options.quality,
      setQuality: (quality) => change({ ...options, quality }),
      offline,
      custom:
        streamOptions && options.quality === "custom"
          ? {
              maxSize: options.maxSize ?? 0,
              mbps: (options.videoBitRate ?? 0) / 1_000_000,
              fps: options.maxFps ?? 0,
            }
          : null,
      message: note || audioError || audioNote || stayAwake.note || quiet.note || null,
      audio: { on: options.audio, disabled: offline, set: (on) => change({ ...options, audio: on }) },
      screenOff: { on: options.screenOff, disabled: offline, set: (on) => change({ ...options, screenOff: on }) },
      stayAwake: {
        on: stayAwake.on,
        disabled: offline || stayAwake.busy || !stayAwake.available,
        set: (on) => {
          clearNotes();
          stayAwake.setOn(on);
        },
      },
      quiet: { on: quiet.on, disabled: quietDisabled, set: setQuiet },
      editInSettings: () => {
        // The phone's Settings lists Stream first; the desktop page shows the category asked for.
        setSettingsCategory("stream");
        onOpenDesk("settings");
      },
    },
    portrait,
    targetIds,
    pin: {
      editing: pinEditing,
      pins,
      max: maxPins,
      atLimit,
      setEditing: (on) => {
        setPinEditing(on);
        setPagesOpen(false);
      },
      toggle: togglePin,
      reset: resetPins,
    },
    pages: {
      open: pagesOpen,
      setOpen: setPagesOpen,
      go: (section) => {
        setPagesOpen(false);
        onOpenDesk(section);
      },
    },
    hide,
    switchLayout: () => {
      setPinEditing(false);
      setPagesOpen(false);
      setLayout(layout === "rail" ? "console" : "rail");
      setOpen(true);
    },
  };

  return layout === "rail" ? <ToolsRail view={view} /> : <ToolsConsole view={view} />;
}

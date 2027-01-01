"use client";

import { createPortal } from "react-dom";
import { useEffect, useRef, useState, useSyncExternalStore, type ReactNode } from "react";
import { ChevronLeft, ChevronRight } from "lucide-react";
import { ControlHeader } from "@/components/adboard/control-header";
import { ControlModes } from "@/components/adboard/control-modes";
import { FollowNotices, FollowPanel } from "@/components/adboard/follow-panel";
import { DeviceGrid } from "@/components/adboard/device-grid";
import { PhoneScreen } from "@/components/adboard/phone-screen";
import { ScreenChips, ScreenGrid } from "@/components/adboard/screen-grid";
import { StatusBar } from "@/components/adboard/status-bar";
import { AppsPanel } from "@/components/adboard/desk/apps-panel";
import { AutomatePanel } from "@/components/adboard/desk/automate-panel";
import { MacrosDesktop } from "@/components/adboard/macros/macros-desktop";
import { MacroDock } from "@/components/adboard/macros/macro-dock";
import { MultiDeviceToolbar } from "@/components/adboard/multi-device-toolbar";
import { SettingsDesktop } from "@/components/adboard/desk/settings-desktop";
import { StoragePanel } from "@/components/adboard/desk/storage-panel";
import {
  AdminPhonesOnly,
  AndroidPhonesOnly,
  DESK_SECTIONS,
  DeskProvider,
  asSection,
  useSectionAllowed,
  type DeskSection,
} from "@/components/adboard/desk/desk-context";
import { GroupsPanel } from "@/components/adboard/desk/groups-panel";
import { UsersPanel } from "@/components/adboard/desk/users-panel";
import { DeveloperPanel } from "@/components/adboard/desk/developer-panel";
import { FilesPanel } from "@/components/adboard/desk/files-panel";
import { HostsPanel } from "@/components/adboard/desk/hosts-panel";
import { EventsPanel } from "@/components/adboard/desk/events-panel";
import { ManagePanel } from "@/components/adboard/desk/manage-panel";
import { Button } from "@/components/ui/button";
import { useADBoard } from "@/hooks/use-adboard";
import { useDesktopShortcuts, useShortcutHint } from "@/hooks/use-desktop-shortcuts";
import { isTopDialog, useFocusTrap } from "@/hooks/use-focus-trap";
import { useNotificationOpen } from "@/hooks/use-notification-open";
import { useStoredFlag, useStoredString } from "@/hooks/use-stored-flag";
import { useVisualViewportLock } from "@/hooks/use-visual-viewport-lock";
import { documentTitle } from "@/lib/ui/document-title";
import { parseMobileStatsMode, type MobileStatsMode } from "@/lib/ui/mobile-stats-mode";
import { cn } from "@/lib/utils";
import { useClipboardSync } from "@/hooks/use-clipboard-sync";
import { useMacroAutomation } from "@/lib/macro/automation-store";
import { useConnectionAlerts } from "@/components/adboard/connection-alert";
import { TouchDiagnostics } from "@/components/adboard/touch-diagnostics";

function subscribeWide(onChange: () => void) {
  const media = window.matchMedia("(min-width: 1024px)");
  media.addEventListener("change", onChange);
  return () => media.removeEventListener("change", onChange);
}

export function ADBoardApp() {
  const [storedSection, setStoredSection] = useStoredString("adboard-section");
  // A page remembered from an earlier sign-in may not be one this person can open now.
  const remembered = asSection(storedSection);
  const rememberedAllowed = useSectionAllowed(remembered);
  const section: DeskSection = rememberedAllowed ? remembered : "control";
  const {
    devices,
    loading,
    error,
    onlineCount,
    activeDevice,
    activeSession,
    activeId,
    selectedIds,
    controlMode,
    setControlMode,
    keyboardOn,
    setKeyboardOn,
    mouseOn,
    setMouseOn,
    cursorMode,
    setCursorMode,
    selectDevice,
    toggleSelected,
    selectAll,
    clearSelected,
    selectGroup,
    broadcastTargets,
    handlePointer,
    handleNav,
    handleInstall,
    lastTap,
    sessions,
  } = useADBoard({ keyboardScope: section === "control" });
  useClipboardSync({ targets: broadcastTargets, mode: controlMode, active: section === "control" });
  // Macro scheduler tick + device list for the task queue.
  useMacroAutomation(devices);
  useConnectionAlerts(devices);

  const [storedFillWindow, setFillWindow] = useStoredFlag("adboard-fill-window", false);
  const wide = useSyncExternalStore(
    subscribeWide,
    () => window.matchMedia("(min-width: 1024px)").matches,
    () => false,
  );
  // Mobile always fills; Fill toggle stays desktop-only.
  const fillWindow = wide ? storedFillWindow : true;
  const [devicesOpen, setDevicesOpen] = useState(false);
  // Macros panel in Control: right side on desktop, a sheet on phones.
  const [storedMacroDock, setStoredMacroDock] = useStoredString("adboard-macro-dock");
  const macroDockOpen = storedMacroDock === "open";
  const setMacroDockOpen = (open: boolean) => setStoredMacroDock(open ? "open" : "closed");
  // Desktop side panels fold to a thin rail so the phone gets the width.
  const [screensCollapsed, setScreensCollapsed] = useStoredFlag("adboard-screens-collapsed", false);
  const [devicesCollapsed, setDevicesCollapsed] = useStoredFlag("adboard-devices-collapsed", false);
  const [screensOpen, setScreensOpen] = useState(false);
  const [gridView, setGridView] = useStoredFlag("adboard-grid-view", false);

  const setFill = (on: boolean) => {
    if (!wide) return;
    setFillWindow(on);
    if (on) setDevicesOpen(false);
  };

  const [storedStatsMode, setStoredStatsMode] = useStoredString("adboard-mobile-stats-mode");
  const mobileStatsMode = parseMobileStatsMode(storedStatsMode);
  const setMobileStatsMode = (mode: MobileStatsMode) => setStoredStatsMode(mode);

  const [focusTool, setFocusTool] = useState<string | null>(null);
  const [openedFor, setOpenedFor] = useState<string | null>(null);
  const [lastSeen, setLastSeen] = useState<Record<string, number>>({});
  const seenRef = useRef<Record<string, number>>({});
  const statusRef = useRef<Map<string, string>>(new Map());

  useEffect(() => {
    const now = Date.now();
    let changed = false;
    for (const device of devices) {
      const before = statusRef.current.get(device.id);
      if (device.status === "online") {
        seenRef.current[device.id] = now;
        if (before !== "online") changed = true;
      } else if (before === "online") {
        changed = true;
      }
      statusRef.current.set(device.id, device.status);
    }
    if (changed) setLastSeen({ ...seenRef.current });
  }, [devices]);

  useEffect(() => {
    // Keep grid mode when resizing; only clear the mobile sheet overlays.
    if (wide) {
      setDevicesOpen(false);
      setScreensOpen(false);
    }
  }, [wide]);

  const open = (next: DeskSection, tool?: string, deviceId?: string) => {
    if (deviceId) {
      selectDevice({ deviceId, ctrlKey: false, shiftKey: false, metaKey: false });
    }
    setFocusTool(tool ?? null);
    setOpenedFor(deviceId ?? null);
    setStoredSection(next);
  };
  useNotificationOpen(() => open("events"));

  const onPointer = async (event: {
    phase: "down" | "move" | "up" | "cancel" | "hover" | "leave";
    point: { x: number; y: number };
    frameWidth: number;
    frameHeight: number;
    tool: "finger" | "mouse";
    replay?: boolean;
  }) => {
    await handlePointer(
      event.phase,
      event.point,
      event.frameWidth,
      event.frameHeight,
      event.tool,
      event.replay,
    );
  };

  const macroDockSide = macroDockOpen && wide && !fillWindow;
  const macroSheet = macroDockOpen && !wide;
  const showDevices = wide ? !fillWindow && !gridView && !macroDockSide : devicesOpen && !macroSheet;
  const dockedScreens = wide && !fillWindow && !gridView;
  const screenSheet = screensOpen && !dockedScreens && wide && !gridView;
  const mobileControl = !wide && section === "control";
  const devicesSheet = showDevices && !wide;
  // The sheets hold the keyboard while they are open, and Escape closes the one on top. A question or menu opened from
  // one is on top of it, and takes Escape first.
  const macroSheetRef = useRef<HTMLElement>(null);
  const devicesSheetRef = useRef<HTMLElement>(null);
  const screenSheetRef = useRef<HTMLDivElement>(null);
  useFocusTrap(macroSheetRef, macroSheet && section === "control");
  useFocusTrap(devicesSheetRef, devicesSheet && section === "control");
  useFocusTrap(screenSheetRef, screenSheet && section === "control");
  const sheetOpen = macroSheet || devicesSheet || screenSheet;
  useEffect(() => {
    if (!sheetOpen) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      if (isTopDialog(macroSheetRef.current)) setStoredMacroDock("closed");
      else if (isTopDialog(devicesSheetRef.current)) setDevicesOpen(false);
      else if (isTopDialog(screenSheetRef.current)) setScreensOpen(false);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [sheetOpen, setStoredMacroDock]);
  // Mobile Control collapses the desk header into the floating Desk menu.
  const showHeader = section !== "control" || (wide && !fillWindow);
  useVisualViewportLock(true);

  const sidePanels = dockedScreens && section === "control";
  const hint = useShortcutHint();
  useDesktopShortcuts(sidePanels, {
    screens: () => setScreensCollapsed(!screensCollapsed),
    devices: () => setDevicesCollapsed(!devicesCollapsed),
  });

  const activeName = activeDevice?.name ?? null;
  const sectionLabel = DESK_SECTIONS.find((item) => item.id === section)?.label;
  useEffect(() => {
    document.title = documentTitle({ section, sectionLabel, gridView, deviceName: activeName });
  }, [section, sectionLabel, gridView, activeName]);

  return (
    <DeskProvider
      value={{
        section,
        focusTool,
        openedFor,
        devices,
        activeDevice,
        targets: broadcastTargets,
        sessions,
        lastSeen,
        open,
        selectDevice,
      }}
    >
    <div
      className="pc-shell fixed flex flex-col overflow-hidden"
      data-ui-build="pc-shell-v153"
    >
      <div className="pc-atmosphere" aria-hidden />
      {/* Keyboard users: jump past the section bar. Visible only when focused. */}
      <a
        href="#pc-main"
        data-skip-link
        className="sr-only focus:not-sr-only focus:absolute focus:left-2 focus:top-2 focus:z-50 focus:rounded-lg focus:bg-[var(--pc-panel)] focus:px-3 focus:py-2 focus:text-sm focus:text-[var(--pc-ink)] focus:outline focus:outline-2 focus:outline-[var(--pc-accent)]"
      >
        Skip to content
      </a>
      {showHeader && (
        <ControlHeader
          onlineCount={onlineCount}
          totalCount={devices.length}
          section={section}
          onSection={(next) => open(next)}
        />
      )}

      <main
        id="pc-main"
        tabIndex={-1}
        className={cn(
          "relative z-10 flex min-h-0 flex-1 flex-col overflow-hidden outline-none",
          section !== "control"
            ? "px-3 py-2 lg:px-4 lg:py-3"
            : !fillWindow && !mobileControl && "px-2 py-2 lg:px-4 lg:py-3",
        )}
      >
        {loading && (
          <div className="flex flex-1 items-center justify-center text-sm text-[var(--pc-muted)]">
            Loading devices…
          </div>
        )}

        {!loading && section !== "control" && (
          <div className="flex min-h-0 flex-1 flex-col overflow-hidden">
            {section === "manage" && (
              <AdminPhonesOnly>
                <ManagePanel />
              </AdminPhonesOnly>
            )}
            {section === "apps" && (
              <AdminPhonesOnly>
                <AndroidPhonesOnly>
                  <AppsPanel />
                </AndroidPhonesOnly>
              </AdminPhonesOnly>
            )}
            {section === "files" && (
              <AndroidPhonesOnly>
                <FilesPanel />
              </AndroidPhonesOnly>
            )}
            {section === "macros" && <MacrosDesktop />}
            {section === "automate" && <AutomatePanel />}
            {section === "developer" && <DeveloperPanel />}
            {section === "hosts" && <HostsPanel desktop />}
            {section === "events" && <EventsPanel desktop />}
            {section === "storage" && <StoragePanel />}
            {section === "users" && <UsersPanel />}
            {section === "groups" && <GroupsPanel />}
            {section === "settings" && <SettingsDesktop />}
          </div>
        )}

        <TouchDiagnostics />
        <FollowNotices />
        {!loading && section === "control" && (
          <>
            {error && !fillWindow && (
              <p className="mb-1 shrink-0 truncate px-1 text-meta text-[var(--pc-warn)]">
                {error}
              </p>
            )}
            <div
              className={cn(
                "flex min-h-0 min-w-0 flex-1 flex-col",
                !fillWindow && "lg:flex-row lg:gap-3",
              )}
            >
            {dockedScreens && screensCollapsed && (
              <PanelRail
                side="left"
                label="Screens"
                count={onlineCount}
                onExpand={() => setScreensCollapsed(false)}
                hintProps={hint("Show screens", "screens")}
              />
            )}
            <div className="flex min-h-0 min-w-0 flex-1 flex-col">
              {/* With the Devices panel open, phones are picked there; the chips
                  stand in for it only when that panel is hidden. */}
              {dockedScreens && devicesCollapsed && !macroDockSide && (
                <div data-side-panel="screens" className="flex min-w-0 shrink-0 items-center pb-2">
                  <ScreenChips devices={devices} activeId={activeId} onSelect={selectDevice} />
                </div>
              )}
              <PhoneScreen
                device={activeDevice}
                devices={devices}
                session={activeSession}
                keyboardOn={keyboardOn}
                mouseOn={mouseOn}
                fillWindow={fillWindow}
                floatingChrome={mobileControl}
                gridView={gridView}
                statsMode={mobileStatsMode}
                onStatsModeChange={setMobileStatsMode}
                onFillWindowChange={setFill}
                onToggleGrid={() => setGridView(!gridView)}
                onFocusDevice={(deviceId) => {
                  selectDevice({
                    deviceId,
                    ctrlKey: false,
                    shiftKey: false,
                    metaKey: false,
                  });
                  setGridView(false);
                }}
                showDevicesButton={!fillWindow && !wide}
                onOpenDevices={() => {
                  setScreensOpen(false);
                  setDevicesOpen(true);
                }}
                showScreensButton={!dockedScreens && wide && !gridView}
                onOpenScreens={() => {
                  setDevicesOpen(false);
                  setScreensOpen(true);
                }}
                onKeyboardChange={setKeyboardOn}
                onMouseChange={setMouseOn}
                cursorMode={cursorMode}
                onCursorModeChange={setCursorMode}
                onPointer={onPointer}
                controlsDock={
                  dockedScreens && devicesCollapsed && !macroDockSide
                    ? "right"
                    : dockedScreens && screensCollapsed
                      ? "left"
                      : "bottom"
                }
                onNav={handleNav}
                onInstall={handleInstall}
                lastTap={lastTap}
                broadcastLabel={`${broadcastTargets.length} target${broadcastTargets.length === 1 ? "" : "s"}`}
                targetIds={broadcastTargets.map((device) => device.id)}
                controlMode={controlMode}
                onControlModeChange={setControlMode}
                selectedIds={selectedIds}
                onToggleSelected={toggleSelected}
                broadcastTargets={broadcastTargets}
                macroDockOpen={macroDockOpen}
                onMacroDockChange={(open) => {
                  if (open) setDevicesOpen(false);
                  setMacroDockOpen(open);
                }}
              />
            </div>

            {macroDockSide && (
              <aside
                data-side-panel="macros"
                className="flex min-h-0 w-[320px] shrink-0 flex-col gap-3 overflow-y-auto pb-2 xl:w-[360px]"
              >
                <PanelHeader title="Macros" side="right" onCollapse={() => setMacroDockOpen(false)} />
                <MacroDock key={activeDevice?.id ?? "none"} devices={devices} controlTargets={broadcastTargets} activeDevice={activeDevice} />
              </aside>
            )}
            {macroSheet &&
              // Portal: sits above the mobile floating controls (fixed, z-20 on body).
              createPortal(
              <aside
                ref={macroSheetRef}
                role="dialog"
                aria-modal="true"
                aria-label="Macros"
                data-macro-sheet
                className="fixed inset-0 z-40 flex flex-col gap-3 overflow-y-auto bg-[var(--pc-paper)] p-3 pb-[max(0.75rem,env(safe-area-inset-bottom))] pt-[max(0.75rem,env(safe-area-inset-top))]"
              >
                <div className="flex items-center justify-between gap-2">
                  <h2 className="t-heading text-[var(--pc-ink)]">Macros</h2>
                  <Button type="button" variant="outline" className="h-11 min-w-11" onClick={() => setMacroDockOpen(false)}>
                    Close
                  </Button>
                </div>
                <MacroDock key={activeDevice?.id ?? "none"} devices={devices} controlTargets={broadcastTargets} activeDevice={activeDevice} />
              </aside>,
              document.body,
            )}

            {showDevices && wide && devicesCollapsed && (
              <PanelRail
                side="right"
                label="Devices"
                count={devices.length}
                onExpand={() => setDevicesCollapsed(false)}
                hintProps={hint("Show devices", "devices")}
              />
            )}
            {showDevices && !(wide && devicesCollapsed) && (
              <aside
                ref={devicesSheetRef}
                data-side-panel={wide ? "devices" : undefined}
                role={!wide ? "dialog" : undefined}
                aria-modal={!wide ? true : undefined}
                aria-label={!wide ? "Devices" : undefined}
                className={cn(
                  "flex min-h-0 flex-col gap-3",
                  wide
                    ? "w-[320px] shrink-0 overflow-y-auto xl:w-[360px]"
                    : "absolute inset-0 z-30 gap-4 overflow-y-auto bg-[var(--pc-paper)] p-3",
                )}
              >
                {wide && (
                  <PanelHeader
                    title="Devices"
                    side="right"
                    onCollapse={() => setDevicesCollapsed(true)}
                    hintProps={hint("Hide devices", "devices")}
                  />
                )}
                {!wide && (
                  <div className="flex items-center justify-between gap-2">
                    <h2 className="t-heading text-[var(--pc-ink)]">
                      Devices
                    </h2>
                    <Button
                      type="button"
                      variant="outline"
                      className="h-11 min-w-11"
                      onClick={() => setDevicesOpen(false)}
                    >
                      Close
                    </Button>
                  </div>
                )}
                {/* Wide: who is controlled sits above the list, in one compact block. */}
                {wide && (
                  <div className="flex flex-col gap-2 [&_.pc-segment]:flex-1" data-devices-controls>
                    <ControlModes
                      compact
                      stretch
                      size="sm"
                      mode={controlMode}
                      onChange={setControlMode}
                      selectedCount={activeId ? 1 : 0}
                      multiCount={selectedIds.size}
                      onlineCount={onlineCount}
                    />
                    <MultiDeviceToolbar
                      compact
                      devices={devices}
                      selectedIds={selectedIds}
                      controlMode={controlMode}
                      targets={broadcastTargets}
                      onSelectAll={selectAll}
                      onClear={clearSelected}
                      onSelectGroup={selectGroup}
                    />
                    <FollowPanel
                      devices={devices}
                      activeId={activeId}
                      selectedIds={selectedIds}
                      controlMode={controlMode}
                      onStarted={() => setControlMode("selected")}
                    />
                  </div>
                )}
                <DeviceGrid
                  hostsHeadingOnly={wide}
                  dense={wide}
                  devices={devices}
                  activeId={activeId}
                  selectedIds={selectedIds}
                  onSelect={(event) => {
                    selectDevice(event);
                    if (
                      !wide &&
                      !event.ctrlKey &&
                      !event.shiftKey &&
                      !event.metaKey
                    ) {
                      setDevicesOpen(false);
                    }
                  }}
                  onToggleSelected={toggleSelected}
                />
                {!wide && (
                  <>
                    <ControlModes
                      mode={controlMode}
                      onChange={setControlMode}
                      selectedCount={activeId ? 1 : 0}
                      multiCount={selectedIds.size}
                      onlineCount={onlineCount}
                    />
                    <MultiDeviceToolbar
                      devices={devices}
                      selectedIds={selectedIds}
                      controlMode={controlMode}
                      targets={broadcastTargets}
                      onSelectAll={selectAll}
                      onClear={clearSelected}
                      onSelectGroup={selectGroup}
                    />
                    <FollowPanel
                      devices={devices}
                      activeId={activeId}
                      selectedIds={selectedIds}
                      controlMode={controlMode}
                      onStarted={() => setControlMode("selected")}
                    />
                  </>
                )}
              </aside>
            )}
            </div>
            {screenSheet && (
              <div
                ref={screenSheetRef}
                role="dialog"
                aria-modal="true"
                aria-label="Screens"
                className="absolute inset-0 z-40 flex flex-col gap-3 overflow-hidden bg-[var(--pc-paper)] p-3"
              >
                <div className="flex items-center justify-between gap-2">
                  <h2 className="t-heading text-[var(--pc-ink)]">
                    Screens
                  </h2>
                  <Button
                    type="button"
                    variant="outline"
                    className="h-11 min-w-11"
                    onClick={() => setScreensOpen(false)}
                  >
                    Close
                  </Button>
                </div>
                <ScreenGrid
                  devices={devices}
                  activeId={activeId}
                  showHeading={false}
                  onSelect={(event) => {
                    selectDevice(event);
                    if (!event.ctrlKey && !event.shiftKey && !event.metaKey) {
                      setScreensOpen(false);
                    }
                  }}
                />
              </div>
            )}
          </>
        )}
      </main>

      {section === "control" && wide && (
        <StatusBar
          device={activeDevice}
          session={activeSession}
          safeBottom
          className="justify-start"
        />
      )}
    </div>
    </DeskProvider>
  );
}

type HintProps = { title: string; "aria-keyshortcuts": string };

function PanelHeader({
  title,
  side,
  onCollapse,
  hintProps,
}: {
  title: string;
  side: "left" | "right";
  onCollapse: () => void;
  hintProps?: HintProps;
}) {
  const icon: ReactNode =
    side === "left" ? <ChevronLeft className="size-4" /> : <ChevronRight className="size-4" />;
  return (
    <div className="flex shrink-0 items-center justify-between gap-2">
      <h2 className="t-heading text-[var(--pc-ink)]">
        {title}
      </h2>
      <Button
        type="button"
        variant="ghost"
        onClick={onCollapse}
        aria-label={`Hide ${title.toLowerCase()}`}
        aria-expanded
        {...hintProps}
        data-panel-collapse={title.toLowerCase()}
        className="h-11 w-11 min-w-11 rounded-xl text-[var(--pc-muted)] hover:bg-[var(--pc-accent-soft)] hover:text-[var(--pc-ink)]"
      >
        {icon}
      </Button>
    </div>
  );
}

/** Folded side panel: one tall button that reopens it. */
function PanelRail({
  side,
  label,
  count,
  onExpand,
  hintProps,
}: {
  side: "left" | "right";
  label: string;
  count: number;
  onExpand: () => void;
  hintProps: HintProps;
}) {
  return (
    <aside data-side-rail={label.toLowerCase()} className="flex min-h-0 w-12 shrink-0 flex-col">
      <button
        type="button"
        onClick={onExpand}
        aria-label={`Show ${label.toLowerCase()}`}
        aria-expanded={false}
        {...hintProps}
        className="flex min-h-0 flex-1 flex-col items-center gap-3 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)]/70 py-3 text-[var(--pc-muted)] hover:bg-[var(--pc-accent-soft)] hover:text-[var(--pc-ink)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--pc-accent)]"
      >
        {side === "left" ? <ChevronRight className="size-4" /> : <ChevronLeft className="size-4" />}
        <span className="text-meta [writing-mode:vertical-rl]">
          {label}
        </span>
        <span className="text-meta text-[var(--pc-ink)]">{count}</span>
      </button>
    </aside>
  );
}

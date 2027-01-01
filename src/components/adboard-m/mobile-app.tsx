"use client";

import { useEffect, useRef, useState, type ReactNode } from "react";
import { PopOutPrompt } from "@/components/adboard/pop-out";
import { readPopOutAsk } from "@/lib/ui/pop-out-link";
import { usePathname, useRouter } from "next/navigation";
import { ChevronLeft } from "lucide-react";
import { ControlModes } from "@/components/adboard/control-modes";
import { FollowNotices, FollowPanel } from "@/components/adboard/follow-panel";
import { DeviceGrid } from "@/components/adboard/device-grid";
import { PhoneScreen } from "@/components/adboard/phone-screen";
import { MultiDeviceToolbar } from "@/components/adboard/multi-device-toolbar";
import { TouchDiagnostics } from "@/components/adboard/touch-diagnostics";
import { useAgentSessionInfo } from "@/components/adboard/sign-in-gate";
import { AppsPanelMobile } from "@/components/adboard-m/apps-panel-mobile";
import { AutomatePanel } from "@/components/adboard/desk/automate-panel";
import { DeveloperPanel } from "@/components/adboard/desk/developer-panel";
import { EventsPanel } from "@/components/adboard/desk/events-panel";
import { FilesPanel } from "@/components/adboard/desk/files-panel";
import { HostsPanel } from "@/components/adboard/desk/hosts-panel";
import { ManagePanel } from "@/components/adboard/desk/manage-panel";
import { EmptyState } from "@/components/adboard/desk/bits";
import { SettingsPanel } from "@/components/adboard/desk/settings-panel";
import { StoragePanel } from "@/components/adboard/desk/storage-panel";
import { MacrosMobile } from "@/components/adboard-m/macros-mobile";
import { MacroDock } from "@/components/adboard/macros/macro-dock";
import { AdminPhonesOnly, AndroidPhonesOnly, DESK_SECTIONS, DeskProvider, asSection, useSectionAllowed, useVisibleSections, type DeskSection } from "@/components/adboard/desk/desk-context";
import { GroupsPanel } from "@/components/adboard/desk/groups-panel";
import { UsersPanel } from "@/components/adboard/desk/users-panel";
import { BottomSheet } from "@/components/adboard-m/bottom-sheet";
import { ConnectionBanner } from "@/components/adboard-m/connection-banner";
import { UpdatePrompt } from "@/components/adboard-m/update-prompt";
import { TypeOnPhone } from "@/components/adboard-m/type-on-phone";
import { PhoneStrip } from "@/components/adboard-m/phone-strip";
import { PhoneLabels } from "@/components/adboard-m/phone-labels";
import { TaskbarSheet } from "@/components/adboard-m/taskbar-sheet";
import { usePhonePrefs } from "@/components/adboard-m/phone-prefs";
import { useFeedback } from "@/components/adboard-m/feedback";
import { useTextSize } from "@/components/adboard-m/text-size";
import { MoreScreen } from "@/components/adboard-m/more-screen";
import { MobileNav, tabOf, type MobileTab } from "@/components/adboard-m/mobile-nav";
import { MORE_SECTION_IDS, parseMobilePath, pathForSection, sectionOfRoute } from "@/components/adboard-m/routes";
import { useADBoard } from "@/hooks/use-adboard";
import { useClipboardSync } from "@/hooks/use-clipboard-sync";
import { useStoredFlag, useStoredString } from "@/hooks/use-stored-flag";
import { useVisualViewportLock } from "@/hooks/use-visual-viewport-lock";
import { sheetIsLeaving, useSheetHistoryStart } from "@/hooks/use-back-closes";
import { useEventAlerts } from "@/lib/events/client";
import { useNotificationOpen } from "@/hooks/use-notification-open";
import { useMacroAutomation } from "@/lib/macro/automation-store";
import { useConnectionAlerts } from "@/components/adboard/connection-alert";
import { useMobileTitle } from "@/components/adboard-m/use-mobile-title";
import { parseMobileStatsMode, type MobileStatsMode } from "@/lib/ui/mobile-stats-mode";
import { BrandMark } from "@/components/brand/brand-logo";

/** Layout state of the mobile app. Own keys: the desktop app never sees them. */
export const MOBILE_KEYS = {
  macroDock: "adboard-m-macro-dock",
  gridView: "adboard-m-grid-view",
} as const;

/** The sections reached from "More" (Control, Macros and Phones have tabs). */
const ALL_MORE_SECTIONS = DESK_SECTIONS.filter((item) => (MORE_SECTION_IDS as readonly string[]).includes(item.id));

/**
 * ADBoard Mobile: one phone-first UI for the browser and the installed app
 * (only Pop out checks whether it is installed). Control is the full-screen phone; every
 * other section sits between a slim header and the bottom navigation. All
 * device state, video and macro logic is the same code the desktop uses.
 */
export function MobileApp({ children }: { children?: ReactNode }) {
  const router = useRouter();
  const route = parseMobilePath(usePathname());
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
    typeOnPhone,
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
  } = useADBoard({ keyboardScope: route.view === "control" || route.view === "devices" });
  useClipboardSync({ targets: broadcastTargets, mode: controlMode, active: route.view === "control" || route.view === "devices" });
  useMacroAutomation(devices);
  useConnectionAlerts(devices);
  useVisualViewportLock(true);
  useSheetHistoryStart();
  /** Open an address. From inside a sheet it takes the sheet's place, so Back does not pass the sheet again. */
  const go = (path: string) => (sheetIsLeaving() ? router.replace(path) : router.push(path));
  useNotificationOpen(() => go("/m/more/events/"));
  const [textSize, setTextSize] = useTextSize();

  const session = useAgentSessionInfo();
  const visibleSections = useVisibleSections();
  const moreSections = ALL_MORE_SECTIONS.filter((item) => visibleSections.some((v) => v.id === item.id));
  const alerts = useEventAlerts();
  const phones = usePhonePrefs();
  const feedback = useFeedback();
  const [taskbarOpen, setTaskbarOpen] = useState(false);
  const [stripOn, setStripOn] = useStoredFlag("adboard-m-strip", true);
  const pickPhone = (deviceId: string) => {
    feedback.tap();
    selectDevice({ deviceId, ctrlKey: false, shiftKey: false, metaKey: false });
    clearSelected(); // the phone you pick is the one you control
  };
  // The Home Screen app sent the person here to pop a phone out (see `@/lib/ui/pop-out-link`).
  const [askedPhone, setAskedPhone] = useState<string | null>(null);
  useEffect(() => {
    const ask = readPopOutAsk(window.location.href);
    if (!ask) return;
    window.history.replaceState(window.history.state, "", ask.rest);
    setTimeout(() => setAskedPhone(ask.deviceId), 0);
  }, []);
  const askedIsHere = askedPhone !== null && devices.some((device) => device.id === askedPhone);
  useEffect(() => {
    if (!askedPhone || !askedIsHere) return;
    selectDevice({ deviceId: askedPhone, ctrlKey: false, shiftKey: false, metaKey: false });
    clearSelected();
    // Once for each ask: picking another phone afterwards is the person's choice.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [askedPhone, askedIsHere]);
  // The ticks show who gets your touches: the viewed phone in Selected, the ticked ones in Multi, every online phone in All.
  const controlledIds = new Set(
    controlMode === "all"
      ? devices.filter((d) => d.status === "online").map((d) => d.id)
      : controlMode === "selected"
        ? activeId
          ? [activeId]
          : []
        : selectedIds,
  );
  const toggleControlled = (id: string, selected: boolean) => {
    if (controlMode === "selected") {
      if (id === activeId && !selected) return; // the viewed phone stays controlled in Selected
      if (selected && activeId && id !== activeId) toggleSelected(activeId, true); // keep it when adding another
    } else if (controlMode === "all") {
      return; // every online phone is already controlled; pick Multi to choose
    }
    toggleSelected(id, selected);
  };
  const selectAllOnline = () => {
    feedback.tap();
    for (const device of devices) if (device.status === "online") toggleSelected(device.id, true);
  };
  // The desk section on screen. "more" (the list) and "root" show none.
  const section = asSection(sectionOfRoute(route));
  // A page typed into the address bar (or remembered) that this person may not open shows a plain notice.
  const blocked = !useSectionAllowed(section);
  const listOpen = route.view === "more";
  const devicesOpen = route.view === "devices";
  const [storedMacroDock, setStoredMacroDock] = useStoredString(MOBILE_KEYS.macroDock);
  const macroDockOpen = storedMacroDock === "open";
  const [gridView, setGridView] = useStoredFlag(MOBILE_KEYS.gridView, false);
  const [storedStatsMode, setStoredStatsMode] = useStoredString("adboard-mobile-stats-mode");
  const statsMode = parseMobileStatsMode(storedStatsMode);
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

  const sectionLabel = DESK_SECTIONS.find((item) => item.id === section)?.label;
  const activeName = activeDevice?.name ?? null;
  useMobileTitle({ section, sectionLabel: listOpen ? "More" : sectionLabel, gridView, deviceName: activeName });

  const open = (next: DeskSection, tool?: string, deviceId?: string) => {
    if (deviceId) selectDevice({ deviceId, ctrlKey: false, shiftKey: false, metaKey: false });
    setFocusTool(tool ?? null);
    setOpenedFor(deviceId ?? null);
    go(pathForSection(next));
  };

  const onTab = (tab: MobileTab) => {
    feedback.tap();
    go(tab === "devices" ? "/m/devices/" : tab === "more" ? "/m/more/" : pathForSection(tab));
  };
  const closeDevices = () => router.replace(pathForSection("control"));

  const badge = alerts.unseen;
  // Home Screen icon badge: unseen warnings and errors (where the browser supports it).
  useEffect(() => {
    const nav = navigator as Navigator & { setAppBadge?: (n?: number) => Promise<void>; clearAppBadge?: () => Promise<void> };
    if (badge > 0) void nav.setAppBadge?.(badge)?.catch(() => {});
    else void nav.clearAppBadge?.()?.catch(() => {});
  }, [badge]);
  const control = route.view === "control" || route.view === "devices";
  const showHeader = !control && route.view !== "root";
  const title = listOpen ? "More" : sectionLabel;

  return (
    <DeskProvider
      value={{ section, focusTool, openedFor, devices, activeDevice, targets: broadcastTargets, sessions, lastSeen, open, selectDevice }}
    >
      <div className="pc-shell fixed flex flex-col overflow-hidden" data-m-app data-ui-build="adboard-m-v85">
        <div className="pc-atmosphere" aria-hidden />
        <div data-m-top-cap aria-hidden />
        {showHeader && (
          <header className="relative z-10 flex shrink-0 items-center gap-1 border-b border-[var(--pc-line)] px-3">
            {route.view === "section" && (
              <button
                type="button"
                data-m-back
                aria-label="Back to More"
                onClick={() => go("/m/more/")}
                className="-ml-2 inline-flex size-11 shrink-0 items-center justify-center rounded-xl text-[var(--pc-ink)]"
              >
                <ChevronLeft className="size-5" aria-hidden />
              </button>
            )}
            {route.view !== "section" && <BrandMark className="mr-1.5 size-7 shrink-0" />}
            <h1 className="min-w-0 flex-1 truncate py-2.5 t-heading text-[var(--pc-ink)]" data-m-title>
              {title}
            </h1>
            <span
              className={`inline-block size-2 rounded-full ${onlineCount > 0 ? "bg-[var(--pc-signal)]" : "bg-[var(--pc-warn)]"}`}
              aria-hidden
            />
            <span className="text-xs text-[var(--pc-ink)]">
              {onlineCount}/{devices.length}
            </span>
          </header>
        )}

        <UpdatePrompt />
        {!loading && <ConnectionBanner error={error} />}

        <main className="relative z-10 flex min-h-0 flex-1 flex-col overflow-hidden" data-m-section={listOpen ? "more" : section}>
          {children}
          {loading && (
            <div className="flex flex-1 items-center justify-center text-sm text-[var(--pc-muted)]">Loading devices…</div>
          )}
          {!loading && listOpen && (
            <MoreScreen
              sections={moreSections}
              onOpen={(id) => open(id)}
              eventsUnseen={badge}
              eventsWorst={alerts.worst}
              onCustomizeTaskbar={() => setTaskbarOpen(true)}
              textSize={textSize}
              onTextSize={setTextSize}
              stripOn={stripOn}
              onStrip={setStripOn}
              haptics={feedback.haptics}
              onHaptics={feedback.setHaptics}
              sounds={feedback.sounds}
              onSounds={feedback.setSounds}
              account={{
                show: session.authRequired || session.canSetPassword,
                authRequired: session.authRequired,
                username: session.username,
                openAccount: session.openAccount,
                signOut: session.signOut,
              }}
            />
          )}
          {!loading && !control && !listOpen && route.view !== "root" && blocked && (
            <div className="flex min-h-0 flex-1 flex-col overflow-hidden px-3 py-4" data-no-access>
              <EmptyState title="You do not have access to this page.">Ask a Global Admin if you need it.</EmptyState>
            </div>
          )}
          {!loading && !control && !listOpen && route.view !== "root" && !blocked && (
            <div className="flex min-h-0 flex-1 flex-col overflow-hidden px-3 py-2">
              {section === "manage" && (
                <AdminPhonesOnly>
                  <ManagePanel />
                </AdminPhonesOnly>
              )}
              {section === "apps" && (
                <AdminPhonesOnly>
                  <AndroidPhonesOnly>
                    <AppsPanelMobile />
                  </AndroidPhonesOnly>
                </AdminPhonesOnly>
              )}
              {section === "files" && (
                <AndroidPhonesOnly>
                  <FilesPanel />
                </AndroidPhonesOnly>
              )}
              {section === "macros" && <MacrosMobile />}
              {section === "automate" && <AutomatePanel />}
              {section === "developer" && <DeveloperPanel />}
              {section === "hosts" && <HostsPanel />}
              {section === "events" && <EventsPanel />}
              {section === "storage" && <StoragePanel />}
              {section === "users" && <UsersPanel />}
              {section === "groups" && <GroupsPanel />}
              {section === "settings" && <SettingsPanel />}
            </div>
          )}
          <TouchDiagnostics />
          <FollowNotices />
          {!loading && control && (
            <>
              {stripOn && (
              <PhoneStrip
                devices={devices}
                activeId={activeId}
                favs={phones.favs}
                notes={phones.notes}
                onPick={pickPhone}
                onSelectAllOnline={selectAllOnline}
              />
              )}
              <PhoneScreen
                device={activeDevice}
                devices={devices}
                session={activeSession}
                keyboardOn={keyboardOn}
                mouseOn={mouseOn}
                fillWindow
                floatingChrome
                gridView={gridView}
                statsMode={statsMode}
                onStatsModeChange={(mode: MobileStatsMode) => setStoredStatsMode(mode)}
                onFillWindowChange={() => {}}
                onToggleGrid={() => setGridView(!gridView)}
                onFocusDevice={(deviceId) => {
                  selectDevice({ deviceId, ctrlKey: false, shiftKey: false, metaKey: false });
                  setGridView(false);
                }}
                showDevicesButton
                onOpenDevices={() => go("/m/devices/")}
                onEditTaskbar={() => setTaskbarOpen(true)}
                popOutAsked={askedPhone !== null && askedPhone === activeId}
                onPopOutAnswered={() => setAskedPhone(null)}
                onKeyboardChange={setKeyboardOn}
                onMouseChange={setMouseOn}
                cursorMode={cursorMode}
                onCursorModeChange={setCursorMode}
                onPointer={async (event) => {
                  await handlePointer(event.phase, event.point, event.frameWidth, event.frameHeight, event.tool, event.replay);
                }}
                controlsDock="bottom"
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
                onMacroDockChange={(next) => {
                  if (next && devicesOpen) closeDevices();
                  setStoredMacroDock(next ? "open" : "closed");
                }}
              />
              {askedPhone && !askedIsHere && <PopOutPrompt popOut={null} name="" error={null} onClose={() => setAskedPhone(null)} />}
              {keyboardOn && !gridView && (
                <TypeOnPhone
                  onType={typeOnPhone}
                  disabled={!activeDevice || activeDevice.status !== "online" || broadcastTargets.length === 0}
                />
              )}
            </>
          )}
        </main>

        {route.view !== "root" && (
          <MobileNav active={tabOf(route)} badge={route.view === "section" && route.section === "events" ? 0 : badge} onPick={onTab} />
        )}

        {/* Not under the Phones sheet: one sheet at a time, so Back always closes the one you see. */}
        {route.view === "control" && macroDockOpen && (
          <BottomSheet title="Macros" full onClose={() => setStoredMacroDock("closed")} dataSheet="macros">
            <MacroDock key={activeDevice?.id ?? "none"} devices={devices} controlTargets={broadcastTargets} activeDevice={activeDevice} />
          </BottomSheet>
        )}

        {devicesOpen && (
          <BottomSheet title="Phones" onClose={closeDevices} hasAddress dataSheet="devices">
            {/* At the top, so the fixed actions below do not leave the list no room. */}
            <FollowPanel
              devices={devices}
              activeId={activeId}
              selectedIds={selectedIds}
              controlMode={controlMode}
              onStarted={() => setControlMode("selected")}
            />
            <PhoneStrip devices={devices} activeId={activeId} favs={phones.favs} notes={phones.notes} onPick={(id) => { pickPhone(id); closeDevices(); }} onlyFavs className="-mx-3" />
            <DeviceGrid
              devices={devices}
              activeId={activeId}
              selectedIds={controlledIds}
              onSelect={(event) => {
                selectDevice(event);
                // A plain tap picks this phone alone: the other ticks are cleared and
                // control goes to it. Ticking boxes still adds more phones.
                if (!event.ctrlKey && !event.shiftKey && !event.metaKey) {
                  clearSelected();
                  closeDevices();
                }
              }}
              onToggleSelected={toggleControlled}
            />
            <PhoneLabels devices={devices} favs={phones.favs} notes={phones.notes} onToggleFav={phones.toggleFav} onNote={phones.setNote} />
            {/* Stays in reach at the bottom of the sheet while the list scrolls. */}
            <div data-m-sheet-actions className="flex flex-col gap-3">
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
            </div>
          </BottomSheet>
        )}
        {taskbarOpen && <TaskbarSheet onClose={() => setTaskbarOpen(false)} />}
      </div>
    </DeskProvider>
  );
}

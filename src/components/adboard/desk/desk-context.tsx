"use client";

import { createContext, useContext, useMemo } from "react";
import type { SelectionEvent } from "@/hooks/use-adboard";
import type { Device, SessionStatus } from "@/lib/devices/types";
import { canAdminister, sectionAllowed } from "@/lib/access/access-core";
import { isIphone } from "@/lib/devices/phone-kind";
import { useAgentSessionInfo } from "@/components/adboard/sign-in-gate";

export const DESK_SECTIONS = [
  { id: "control", label: "Control" },
  { id: "manage", label: "Manage" },
  { id: "apps", label: "Apps" },
  { id: "files", label: "Files" },
  { id: "macros", label: "Macros" },
  { id: "automate", label: "Shell Automation" },
  { id: "developer", label: "Developer" },
  { id: "hosts", label: "Hosts" },
  { id: "events", label: "Events" },
  { id: "storage", label: "Storage" },
  { id: "users", label: "Users" },
  { id: "groups", label: "Groups" },
  { id: "settings", label: "Settings" },
] as const;

export type DeskSection = (typeof DESK_SECTIONS)[number]["id"];

export function asSection(value: string | null): DeskSection {
  return DESK_SECTIONS.some((item) => item.id === value) ? (value as DeskSection) : "control";
}

export interface DeskValue {
  section: DeskSection;
  focusTool: string | null;
  /** The phone this page was opened for (from that phone's own menu), or null. */
  openedFor: string | null;
  devices: Device[];
  activeDevice: Device | null;
  targets: Device[];
  sessions: Map<string, SessionStatus>;
  lastSeen: Record<string, number>;
  /** iPhones are connected, but this page does not list them (`AndroidPhonesOnly`). */
  iphonesLeftOut?: boolean;
  open: (section: DeskSection, tool?: string, deviceId?: string) => void;
  selectDevice: (event: SelectionEvent) => void;
}

const DeskContext = createContext<DeskValue | null>(null);

export function DeskProvider({
  value,
  children,
}: {
  value: DeskValue;
  children: React.ReactNode;
}) {
  return <DeskContext.Provider value={value}>{children}</DeskContext.Provider>;
}

export function useDesk() {
  const value = useContext(DeskContext);
  if (!value) throw new Error("useDesk must be used inside DeskProvider");
  return value;
}

export function useDeskOptional() {
  return useContext(DeskContext);
}

/** The pages this person may open: a Global Admin sees all of them, everyone else only what they can use. */
export function useVisibleSections() {
  const { isGlobalAdmin, capabilities, authRequired } = useAgentSessionInfo();
  return useMemo(
    () => DESK_SECTIONS.filter((item) => sectionAllowed(item.id, isGlobalAdmin, capabilities) && (authRequired || !ACCOUNT_SECTIONS.has(item.id))),
    [isGlobalAdmin, capabilities, authRequired],
  );
}

/** Pages that mean nothing until accounts exist (set the first password to turn sign-in on). */
const ACCOUNT_SECTIONS: ReadonlySet<string> = new Set(["users", "groups"]);

/** Whether `section` may be shown to this person (a page remembered from an earlier sign-in may not be). */
export function useSectionAllowed(section: string): boolean {
  const { isGlobalAdmin, capabilities, authRequired } = useAgentSessionInfo();
  return sectionAllowed(section, isGlobalAdmin, capabilities) && (authRequired || !ACCOUNT_SECTIONS.has(section));
}

/** The same desk with only some of its phones. */
function withPhones(desk: DeskValue, keep: (device: Device) => boolean): DeskValue {
  const devices = desk.devices.filter(keep);
  const ids = new Set(devices.map((device) => device.id));
  return {
    ...desk,
    devices,
    targets: desk.targets.filter((device) => ids.has(device.id)),
    activeDevice: desk.activeDevice && ids.has(desk.activeDevice.id) ? desk.activeDevice : null,
  };
}

/**
 * Power, installs and similar tools act on phones the person is Full Admin of: for anyone but a Global Admin the page
 * below sees only those phones (the agent refuses the rest anyway).
 */
export function AdminPhonesOnly({ children }: { children: React.ReactNode }) {
  const desk = useDesk();
  const { isGlobalAdmin } = useAgentSessionInfo();
  const restricted = useMemo(() => withPhones(desk, canAdminister), [desk]);
  if (isGlobalAdmin) return <>{children}</>;
  return <DeskProvider value={restricted}>{children}</DeskProvider>;
}

/**
 * Apps, files, shell jobs and logcat need adb, which an iPhone does not have: the page below does not list iPhones, and
 * its phone picker says so (`IphonesLeftOut`).
 */
export function AndroidPhonesOnly({ children }: { children: React.ReactNode }) {
  const desk = useDesk();
  const android = useMemo<DeskValue>(
    () => ({ ...withPhones(desk, (device) => !isIphone(device)), iphonesLeftOut: desk.devices.some(isIphone) }),
    [desk],
  );
  return <DeskProvider value={android}>{children}</DeskProvider>;
}

"use client";

import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { ChevronRight } from "lucide-react";
import { devicesClient } from "@/lib/api/client";
import type { Device } from "@/lib/devices/types";
import { ConfirmDialog } from "@/components/adboard/desk/bits";
import { DESK_SECTIONS, useDeskOptional } from "@/components/adboard/desk/desk-context";
import { RecoveryDialog } from "@/components/adboard/recovery-dialog";
import { VirtualDisplayDialog } from "@/components/adboard/virtual-display-dialog";
import { useBackCloses } from "@/hooks/use-back-closes";
import { useMenuKeys } from "@/hooks/use-menu-keys";
import { isVirtualKey } from "@/lib/devices/virtual-display";
import { RECOVERY } from "@/lib/ui/phone-recovery";
import { agentBaseUrl } from "@/lib/api/auth";
import { atLeast, levelOf, sectionAllowed, type Level } from "@/lib/access/access-core";
import { PhoneDetailsDialog } from "@/components/adboard/desk/phone-details-dialog";
import { useAgentSessionInfo } from "@/components/adboard/sign-in-gate";

/** Something the menu does to this phone. Each asks first. */
type MenuOp = "reconnect" | "restartAdb" | "reboot" | "shutdown";

/** `need`: the level a person must have on the phone (the agent checks the same rule on every request). */
const ACTIONS: Array<{ id: MenuOp; label: string; need: Level }> = [
  { id: "reconnect", label: RECOVERY.reconnect.label, need: "admin" },
  { id: "restartAdb", label: RECOVERY.restartAdb.label, need: "admin" },
  { id: "reboot", label: "Reboot", need: "admin" },
  { id: "shutdown", label: "Shutdown", need: "admin" },
];

/** Pages opened with this phone picked. The row names the page, so nothing here looks like it acts at once. */
const PAGES: Array<{ id: string; label: string; need: Level; section: "manage" | "apps" | "developer" | "files"; tool?: string }> = [
  { id: "install", label: "Install an APK", section: "apps", tool: "install", need: "admin" },
  { id: "packages", label: "Start, stop or remove apps", section: "apps", tool: "packages", need: "control" },
  { id: "shell", label: "ADB shell", section: "developer", tool: "shell", need: "admin" },
  { id: "files", label: "Browse files", section: "files", need: "admin" },
  { id: "info", label: "Device information", section: "manage", tool: "info", need: "view" },
];

/** What an iPhone's menu offers: what ADBoard can do to one (no adb, APKs, packages or shell). */
const IOS_ITEM_IDS = new Set(["reconnect", "info"]);

const ITEM =
  "flex min-h-11 w-full items-center gap-2 rounded-lg px-3 text-left text-sm leading-5 text-[var(--pc-ink)] hover:bg-[var(--pc-accent-soft)]";

export function DeviceMenu({
  device,
  anchor,
  onClose,
}: {
  device: Device;
  anchor: HTMLElement | null;
  onClose: () => void;
}) {
  const desk = useDeskOptional();
  const ref = useRef<HTMLDivElement>(null);
  const [note, setNote] = useState<string | null>(null);
  const [confirm, setConfirm] = useState<MenuOp | null>(null);
  const [busy, setBusy] = useState(false);
  const [virtualOpen, setVirtualOpen] = useState(false);
  const [detailsOpen, setDetailsOpen] = useState(false);
  const session = useAgentSessionInfo();
  const level = levelOf(device);
  const virtual = isVirtualKey(device.serial);
  const ios = device.platform === "ios";
  // A dialog opened from here sits on the page body, outside the menu: it takes the clicks and keys until it closes.
  const dialogOpen = confirm !== null || virtualOpen || detailsOpen;

  useEffect(() => {
    if (dialogOpen) return;
    const onPointer = (event: PointerEvent) => {
      if (!ref.current?.contains(event.target as Node)) onClose();
    };
    window.addEventListener("pointerdown", onPointer);
    return () => window.removeEventListener("pointerdown", onPointer);
  }, [onClose, dialogOpen]);

  useLayoutEffect(() => {
    const menu = ref.current;
    if (!menu) return;
    const place = () => {
      const margin = 8;
      const width = menu.offsetWidth;
      const height = menu.offsetHeight;
      const rect = anchor?.getBoundingClientRect();
      let left = rect ? rect.right - width : margin;
      let top = rect ? rect.bottom + 4 : margin;
      left = Math.max(margin, Math.min(left, window.innerWidth - width - margin));
      if (top + height > window.innerHeight - margin) {
        top = Math.max(margin, (rect?.top ?? height) - height - 4);
      }
      menu.style.left = `${left}px`;
      menu.style.top = `${top}px`;
      menu.style.visibility = "visible";
    };
    place();
    window.addEventListener("resize", place);
    window.addEventListener("scroll", place, true);
    return () => {
      window.removeEventListener("resize", place);
      window.removeEventListener("scroll", place, true);
    };
  }, [anchor]);
  // After the menu is placed: a hidden menu cannot take focus.
  useMenuKeys(ref, onClose, !dialogOpen);
  useBackCloses(onClose);

  async function run(op: MenuOp) {
    setBusy(true);
    try {
      const response = await devicesClient.runCommand([device], op);
      const result = response.results[0];
      setNote(result?.ok ? result.output || "Done" : result?.error || "Failed");
    } catch (error) {
      setNote(error instanceof Error ? error.message : "Failed");
    } finally {
      setBusy(false);
      setConfirm(null);
    }
  }

  const offered = (item: { id: string; need: Level }) => !virtual && (!ios || IOS_ITEM_IDS.has(item.id)) && atLeast(level, item.need);
  // A page this person cannot open is not offered (Manage, Apps and the rest hold tools for Full Admins).
  const pages = desk ? PAGES.filter((item) => offered(item) && sectionAllowed(item.section, session.isGlobalAdmin, session.capabilities)) : [];

  return createPortal(
    <>
    <div
      ref={ref}
      data-device-menu={device.id}
      role="menu"
      aria-label={`Actions for ${device.name}`}
      style={{ visibility: "hidden" }}
      className={`fixed z-50 max-h-[calc(100dvh-1rem)] w-64 max-w-[calc(100vw-1rem)] overflow-y-auto rounded-xl border border-[var(--pc-line)] bg-[var(--pc-paper)] p-1 shadow-lg${detailsOpen ? " hidden" : ""}`}
    >
      {ACTIONS.filter(offered).map((item) => (
        <button key={item.id} type="button" role="menuitem" disabled={busy} className={ITEM} onClick={() => setConfirm(item.id)} data-menu-action={item.id}>
          {item.label}
        </button>
      ))}
      {!ios && atLeast(level, "admin") && (
        <button type="button" role="menuitem" disabled={busy} className={ITEM} onClick={() => setVirtualOpen(true)} data-virtual-display-item>
          {virtual ? "Virtual display" : "Add virtual display"}
        </button>
      )}
      {agentBaseUrl() !== null && (
        <button type="button" role="menuitem" className={ITEM} onClick={() => setDetailsOpen(true)} data-phone-details-item>
          {atLeast(level, "admin") ? "Details and access" : "Details"}
        </button>
      )}
      {pages.length > 0 && <div role="separator" className="mx-3 my-1 border-t border-[var(--pc-line)]" />}
      {pages.map((item) => {
        const page = DESK_SECTIONS.find((section) => section.id === item.section)?.label;
        return (
          <button
            key={item.id}
            type="button"
            role="menuitem"
            disabled={busy}
            className={ITEM}
            aria-label={`${item.label}, opens ${page}`}
            data-menu-page={item.id}
            onClick={() => {
              desk?.open(item.section, item.tool, device.id);
              onClose();
            }}
          >
            <span className="min-w-0 flex-1">{item.label}</span>
            <span className="flex shrink-0 items-center text-meta text-[var(--pc-muted)]" aria-hidden>
              {page}
              <ChevronRight className="size-3.5" />
            </span>
          </button>
        );
      })}
      {note && (
        <p role="status" className="px-3 py-1 text-meta text-[var(--pc-muted)]" data-menu-note>
          {note}
        </p>
      )}
    </div>
    {virtualOpen && <VirtualDisplayDialog device={device} onClose={onClose} />}
    {(confirm === "reconnect" || confirm === "restartAdb") && (
      <RecoveryDialog
        reconnect={confirm === "reconnect" ? [device] : undefined}
        restartAdb={confirm === "restartAdb" ? [device] : undefined}
        busy={busy}
        onCancel={() => setConfirm(null)}
        onConfirm={() => void run(confirm)}
      />
    )}
    {(confirm === "reboot" || confirm === "shutdown") && (
      <ConfirmDialog
        title={confirm === "reboot" ? "Reboot Device?" : "Shut down device?"}
        body={<p>{device.name}</p>}
        confirmLabel={confirm === "reboot" ? "Reboot" : "Shutdown"}
        busy={busy}
        onCancel={() => setConfirm(null)}
        onConfirm={() => void run(confirm)}
      />
    )}
    {detailsOpen && <PhoneDetailsDialog device={device} onClose={onClose} />}
    </>,
    document.body,
  );
}

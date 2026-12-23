"use client";

import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { devicesClient } from "@/lib/api/client";
import type { Device } from "@/lib/devices/types";
import { ConfirmDialog } from "@/components/adboard/desk/bits";
import { useDeskOptional } from "@/components/adboard/desk/desk-context";
import { VirtualDisplayDialog } from "@/components/adboard/virtual-display-dialog";
import { isVirtualKey } from "@/lib/devices/virtual-display";
import { agentBaseUrl } from "@/lib/api/auth";
import { atLeast, levelOf, sectionAllowed, type Level } from "@/lib/access/access-core";
import { PhoneDetailsDialog } from "@/components/adboard/desk/phone-details-dialog";
import { useAgentSessionInfo } from "@/components/adboard/sign-in-gate";

/** `need`: the level a person must have on the phone (the agent checks the same rule on every request). */
const ITEMS: Array<{ id: string; label: string; need: Level; run?: boolean; confirm?: string; section?: "manage" | "apps" | "developer" | "files"; tool?: string }> = [
  { id: "reconnect", label: "Reconnect", run: true, need: "admin" },
  { id: "restartAdb", label: "Restart ADB", run: true, need: "admin" },
  { id: "reboot", label: "Reboot", confirm: "Reboot Device?", need: "admin" },
  { id: "shutdown", label: "Shutdown", confirm: "Shut down device?", need: "admin" },
  { id: "screenshot", label: "Screenshot", section: "manage", tool: "screenshot", need: "control" },
  { id: "record", label: "Record", section: "manage", tool: "record", need: "control" },
  { id: "install", label: "Install APK", section: "apps", tool: "install", need: "admin" },
  { id: "uninstall", label: "Uninstall APK", section: "apps", tool: "packages", need: "admin" },
  { id: "launch", label: "Launch App", section: "apps", tool: "packages", need: "control" },
  { id: "forceStop", label: "Force Stop App", section: "apps", tool: "packages", need: "control" },
  { id: "clearData", label: "Clear App Data", section: "apps", tool: "packages", need: "admin" },
  { id: "shell", label: "Open Shell", section: "developer", tool: "shell", need: "admin" },
  { id: "files", label: "File Manager", section: "files", need: "admin" },
  { id: "info", label: "Device Information", section: "manage", tool: "info", need: "view" },
];

/** What an iPhone's menu offers: what ADBoard can do to one (no adb, APKs, packages or shell). */
const IOS_ITEM_IDS = new Set(["reconnect", "screenshot", "record", "info"]);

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
  const [confirm, setConfirm] = useState<"reboot" | "shutdown" | null>(null);
  const [busy, setBusy] = useState(false);
  const [virtualOpen, setVirtualOpen] = useState(false);
  const [detailsOpen, setDetailsOpen] = useState(false);
  const session = useAgentSessionInfo();
  const level = levelOf(device);
  const virtual = isVirtualKey(device.serial);
  const ios = device.platform === "ios";

  useEffect(() => {
    const onPointer = (event: PointerEvent) => {
      // The details dialog is a sibling of the menu: a click inside it is not "outside".
      if ((event.target as Element | null)?.closest?.("[data-access-dialog]")) return;
      if (!ref.current?.contains(event.target as Node)) onClose();
    };
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      // Capture phase: close the menu instead of sending Escape to the phone. The details dialog, when open, closes first.
      if (document.querySelector("[data-access-dialog]")) return;
      event.stopPropagation();
      onClose();
    };
    window.addEventListener("pointerdown", onPointer);
    window.addEventListener("keydown", onKey, true);
    return () => {
      window.removeEventListener("pointerdown", onPointer);
      window.removeEventListener("keydown", onKey, true);
    };
  }, [onClose]);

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

  async function run(op: "reconnect" | "restartAdb" | "reboot" | "shutdown") {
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

  return createPortal(
    <>
    <div
      ref={ref}
      data-device-menu={device.id}
      role="menu"
      style={{ visibility: "hidden" }}
      className={`fixed z-50 max-h-[calc(100dvh-1rem)] w-56 overflow-y-auto rounded-xl border border-[var(--pc-line)] bg-[var(--pc-paper)] p-1 shadow-lg${detailsOpen ? " hidden" : ""}`}
    >
      {!virtual &&
        ITEMS.filter(
          (item) =>
            (!ios || IOS_ITEM_IDS.has(item.id)) &&
            atLeast(level, item.need) &&
            // A page this person cannot open is not offered (Manage, Apps and the rest hold tools for Full Admins).
            (!item.section || sectionAllowed(item.section, session.isGlobalAdmin, session.capabilities)),
        ).map((item) => (
        <button
          key={item.id}
          type="button"
          role="menuitem"
          disabled={busy}
          className="flex min-h-11 w-full items-center rounded-lg px-3 text-left text-sm leading-5 text-[var(--pc-ink)] hover:bg-[var(--pc-accent-soft)]"
          onClick={() => {
            if (item.id === "reboot" || item.id === "shutdown") {
              setConfirm(item.id);
              return;
            }
            if ("run" in item && item.run) {
              void run(item.id as "reconnect" | "restartAdb");
              return;
            }
            if ("section" in item && item.section && desk) {
              desk.open(item.section, "tool" in item ? item.tool : undefined, device.id);
              onClose();
            }
          }}
        >
          {item.label}
        </button>
      ))}
      {!ios && atLeast(level, "admin") && (
        <button
          type="button"
          role="menuitem"
          disabled={busy}
          className="flex min-h-11 w-full items-center rounded-lg px-3 text-left text-sm leading-5 text-[var(--pc-ink)] hover:bg-[var(--pc-accent-soft)]"
          onClick={() => setVirtualOpen(true)}
          data-virtual-display-item
        >
          {virtual ? "Virtual display" : "Add virtual display"}
        </button>
      )}
      {agentBaseUrl() !== null && (
        <button
          type="button"
          role="menuitem"
          className="flex min-h-11 w-full items-center rounded-lg px-3 text-left text-sm leading-5 text-[var(--pc-ink)] hover:bg-[var(--pc-accent-soft)]"
          onClick={() => setDetailsOpen(true)}
          data-phone-details-item
        >
          {atLeast(level, "admin") ? "Details and access" : "Details"}
        </button>
      )}
      {virtualOpen && <VirtualDisplayDialog device={device} onClose={onClose} />}
      {note && <p className="px-2 py-1 text-meta text-[var(--pc-muted)]">{note}</p>}
      {confirm && (
        <ConfirmDialog
          title={confirm === "reboot" ? "Reboot Device?" : "Shut down device?"}
          body={<p>{device.name}</p>}
          confirmLabel={confirm === "reboot" ? "Reboot" : "Shutdown"}
          busy={busy}
          onCancel={() => setConfirm(null)}
          onConfirm={() => void run(confirm)}
        />
      )}
    </div>
    {detailsOpen && <PhoneDetailsDialog device={device} onClose={onClose} />}
    </>,
    document.body,
  );
}

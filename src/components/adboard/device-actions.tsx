"use client";

import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { devicesClient } from "@/lib/api/client";
import { canDo, leftOutLine, type PhoneAction } from "@/lib/devices/phone-kind";
import type { Device } from "@/lib/devices/types";
import { displayWarning, phoneCount } from "@/lib/devices/virtual-display";
import { portraitOf, readPortrait } from "@/hooks/use-force-portrait";
import { ConfirmDialog } from "@/components/adboard/desk/bits";
import { useDeskOptional } from "@/components/adboard/desk/desk-context";
import { RecoveryDialog } from "@/components/adboard/recovery-dialog";
import { useBackCloses } from "@/hooks/use-back-closes";
import { useMenuKeys } from "@/hooks/use-menu-keys";
import { RECOVERY, type RecoveryOp } from "@/lib/ui/phone-recovery";

/**
 * Device actions shared by the floating Tools panel, the desktop More tools
 * popover and taskbar pins, so each runs the same code: restart and quick
 * actions (each asks first), device information and the grid Arrangement.
 * Every action goes to the current control targets through the existing
 * device-command API, without the phones that cannot do it (`canDo`); offline
 * phones are left out by the agent.
 */

export type QuickOp = RecoveryOp | "shutdown";

export const QUICK_ACTIONS: Array<{ op: QuickOp; label: string; hint: string }> = [
  { op: "reconnect", label: RECOVERY.reconnect.label, hint: RECOVERY.reconnect.hint },
  { op: "restartAdb", label: RECOVERY.restartAdb.label, hint: RECOVERY.restartAdb.hint },
  { op: "shutdown", label: "Power off", hint: "Shuts the phone down" },
];

/** The ones the phone on screen can do. */
export function quickActionsFor(device: Device | null) {
  return QUICK_ACTIONS.filter((item) => canDo(item.op, device));
}

/* ------------------------------------------------------------------ */
/* Arrangement: open the grid's Arrangement strip from anywhere.       */
/* ------------------------------------------------------------------ */

export const OPEN_ARRANGEMENT_EVENT = "pc-open-arrangement";
let pendingArrangement = false;

/** Ask the grid to open its Arrangement strip (now, or as soon as it mounts). */
export function requestArrangement() {
  pendingArrangement = true;
  window.dispatchEvent(new Event(OPEN_ARRANGEMENT_EVENT));
}

/** For the grid: true once if an Arrangement request is waiting. */
export function takeArrangementRequest() {
  const waiting = pendingArrangement;
  pendingArrangement = false;
  return waiting;
}

/* ------------------------------------------------------------------ */
/* Minimize: collapse every floating panel to its chip.                */
/* ------------------------------------------------------------------ */

export const MINIMIZE_FLOATS_EVENT = "pc-float-minimize";

export function minimizeFloatingPanels() {
  window.dispatchEvent(new Event(MINIMIZE_FLOATS_EVENT));
}

/* ------------------------------------------------------------------ */

function summarize(results: Array<{ deviceName: string; ok: boolean; output?: string | null; error?: string | null }>) {
  if (results.length === 0) return "No online phone to run on";
  const failed = results.filter((r) => !r.ok);
  if (failed.length === 0) return results.length === 1 ? `${results[0].deviceName}: done` : `Done on ${results.length} phones`;
  return failed.map((r) => `${r.deviceName}: ${r.error || "failed"}`).join(" · ");
}

export function useDeviceActions({
  targets,
  activeDevice,
  onShowGrid,
  gridView,
}: {
  /** Online control targets (Selected / Multi / All). */
  targets: Device[];
  activeDevice: Device | null;
  gridView: boolean;
  onShowGrid?: () => void;
}) {
  const desk = useDeskOptional();
  const [confirm, setConfirm] = useState<"reboot" | QuickOp | null>(null);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  const online = targets.filter((d) => d.status === "online");
  const able = (action: PhoneAction) => online.filter((d) => canDo(action, d, desk?.sessions.get(d.serial)?.backend));
  const nobody = (action: PhoneAction, noPhone: string) =>
    online.length === 0 ? noPhone : (leftOutLine(online.filter((d) => !able(action).includes(d))) ?? noPhone);

  const run = async (op: "reboot" | QuickOp) => {
    const phones = able(op);
    if (phones.length === 0) {
      setNote(nobody(op, "No online phone to run on"));
      return;
    }
    setBusy(true);
    try {
      const response = await devicesClient.runCommand(phones, op);
      setNote(summarize(response.results));
    } catch (error) {
      setNote(error instanceof Error ? error.message : "Failed");
    } finally {
      setBusy(false);
      setConfirm(null);
    }
  };

  const restart = () => {
    if (able("reboot").length === 0) setNote(nobody("reboot", "No online phone to restart"));
    else setConfirm("reboot");
  };

  const quick = (op: QuickOp) => {
    if (able(op).length === 0) setNote(nobody(op, "No online phone to run on"));
    else setConfirm(op);
  };

  const rotate = () => {
    const phones = able("rotate");
    if (phones.length === 0) {
      setNote(nobody("rotate", "No online phone to rotate"));
      return;
    }
    void (async () => {
      setBusy(true);
      try {
        const forced = phones.filter((phone) => (portraitOf(phone.id)?.mode ?? "off") !== "off");
        const response = await devicesClient.runCommand(phones, "rotate");
        setNote(summarize(response.results));
        // Rotate turns a locked phone too, and it stays turned. The phone does it a moment after it answers.
        if (forced.length > 0) window.setTimeout(() => void readPortrait(forced), 800);
      } catch (error) {
        setNote(error instanceof Error ? error.message : "Rotate failed");
      } finally {
        setBusy(false);
      }
    })();
  };

  const openInfo = () => {
    const device = activeDevice ?? online[0] ?? null;
    if (!device || !desk) {
      setNote("No phone selected");
      return;
    }
    desk.open("manage", "info", device.id);
  };

  const openArrangement = () => {
    if (!gridView) onShowGrid?.();
    requestArrangement();
  };

  const asked = confirm ? able(confirm) : [];
  const leftOut = leftOutLine(online.filter((d) => !asked.includes(d)));
  const names = asked.map((d) => d.name).join(", ");
  const phones = phoneCount(asked);
  const displayNote = confirm === "reboot" || confirm === "shutdown" ? displayWarning(confirm, asked) : null;
  const dialog = confirm === "reconnect" || confirm === "restartAdb" ? (
    <RecoveryDialog
      reconnect={confirm === "reconnect" ? asked : undefined}
      restartAdb={confirm === "restartAdb" ? asked : undefined}
      leftOut={leftOut}
      busy={busy}
      onCancel={() => setConfirm(null)}
      onConfirm={() => void run(confirm)}
    />
  ) : confirm ? (
    <ConfirmDialog
      title={confirm === "reboot" ? (phones > 1 ? `Restart ${phones} phones?` : "Restart device?") : phones > 1 ? `Power off ${phones} phones?` : "Power off device?"}
      body={
        <>
          <p className="[overflow-wrap:anywhere]">{names}</p>
          {displayNote && <p className="mt-2 [overflow-wrap:anywhere]">{displayNote}</p>}
          {leftOut && <p className="mt-2 [overflow-wrap:anywhere]">{leftOut}</p>}
        </>
      }
      confirmLabel={confirm === "reboot" ? "Restart" : "Power off"}
      busy={busy}
      requirePhrase={phones > 1 ? (confirm === "reboot" ? "restart" : "power off") : undefined}
      onCancel={() => setConfirm(null)}
      onConfirm={() => void run(confirm)}
    />
  ) : null;

  return { restart, quick, rotate, openInfo, openArrangement, busy, note, clearNote: () => setNote(null), dialog, onlineCount: online.length, setNote };
}

/** Quick Actions menu anchored to a button (floating Tools / taskbar), for the phone on screen. */
export function QuickActionsMenu({
  device,
  anchor,
  busy,
  onPick,
  onClose,
}: {
  device: Device | null;
  anchor: HTMLElement | null;
  busy: boolean;
  onPick: (op: QuickOp) => void;
  onClose: () => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const onPointer = (event: PointerEvent) => {
      const target = event.target as Node;
      if (!ref.current?.contains(target) && !anchor?.contains(target)) onClose();
    };
    window.addEventListener("pointerdown", onPointer);
    return () => window.removeEventListener("pointerdown", onPointer);
  }, [anchor, onClose]);

  useLayoutEffect(() => {
    const menu = ref.current;
    if (!menu) return;
    const margin = 8;
    const rect = anchor?.getBoundingClientRect();
    const width = menu.offsetWidth;
    const height = menu.offsetHeight;
    let left = rect ? rect.left + rect.width / 2 - width / 2 : margin;
    let top = rect ? rect.top - height - 6 : margin;
    if (top < margin) top = rect ? rect.bottom + 6 : margin;
    left = Math.max(margin, Math.min(left, window.innerWidth - width - margin));
    top = Math.max(margin, Math.min(top, window.innerHeight - height - margin));
    menu.style.left = `${left}px`;
    menu.style.top = `${top}px`;
    menu.style.visibility = "visible";
  }, [anchor]);
  // After the menu is placed: a hidden menu cannot take focus.
  useMenuKeys(ref, onClose);
  useBackCloses(onClose);

  return createPortal(
    <div
      ref={ref}
      role="menu"
      aria-label="Device actions"
      data-quick-actions-menu
      style={{ visibility: "hidden" }}
      className="pc-float-shell fixed z-50 flex w-56 max-w-[calc(100vw-16px)] flex-col gap-1 p-1.5"
    >
      {quickActionsFor(device).map((item) => (
        <button
          key={item.op}
          type="button"
          role="menuitem"
          disabled={busy}
          data-quick-action={item.op}
          className="pc-toggle min-h-11 w-full justify-start px-3 py-1.5"
          onClick={() => {
            onPick(item.op);
            onClose();
          }}
        >
          <span className="flex min-w-0 flex-col items-start">
            <span>{item.label}</span>
            <span className="text-left text-meta text-[var(--pc-muted)]">{item.hint}</span>
          </span>
        </button>
      ))}
    </div>,
    document.body,
  );
}

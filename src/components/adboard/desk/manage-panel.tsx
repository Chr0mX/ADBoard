"use client";

import { TriangleAlert } from "lucide-react";
import { useEffect, useState } from "react";
import { devicesClient } from "@/lib/api/client";
import { WirelessAdb } from "@/components/adboard/wireless-adb";
import { PhoneTweaksPanel } from "@/components/adboard/desk/phone-tweaks";
import { IosPhonesCard } from "@/components/adboard/desk/ios-phones-card";
import { androidPhones, canDo, isIphone, leftOutLine } from "@/lib/devices/phone-kind";
import type { Device } from "@/lib/devices/types";
import { displayWarning, phoneCount } from "@/lib/devices/virtual-display";
import { DeviceInformation } from "@/components/adboard/desk/device-information";
import { ForcePortraitBatch } from "@/components/adboard/force-portrait";
import { useDesk } from "@/components/adboard/desk/desk-context";
import { RecoveryDialog } from "@/components/adboard/recovery-dialog";
import { RECOVERY, type RecoveryOp } from "@/lib/ui/phone-recovery";
import {
  ConfirmDialog,
  PanelFrame,
  ResultList,
  TargetChecks,
  formatSeen,
  picked,
  rowsFromCommand,
  useTargets,
  type ResultRow,
} from "@/components/adboard/desk/bits";

const TABS = [
  { id: "info", label: "Information" },
  { id: "actions", label: "Actions" },
  { id: "wireless", label: "Wireless" },
  { id: "tweaks", label: "Tweaks" },
  { id: "iphone", label: "iPhone" },
] as const;

/** The iPhone tab only exists once an iPhone is connected. */
const ANDROID_TABS = TABS.filter((item) => item.id !== "iphone");

/** Only these act on the ticked phones; the others show one phone, or none. */
const BATCH_TABS: ReadonlySet<string> = new Set(["actions", "tweaks"]);

const ACTIONS: Array<{ op: RecoveryOp | "reboot" | "shutdown"; label: string }> = [
  { op: "reconnect", label: RECOVERY.reconnect.label },
  { op: "restartAdb", label: RECOVERY.restartAdb.label },
  { op: "reboot", label: "Reboot" },
  { op: "shutdown", label: "Shutdown" },
];

export function ManagePanel() {
  const desk = useDesk();
  const [tab, setTab] = useState(desk.focusTool && TABS.some((item) => item.id === desk.focusTool) ? desk.focusTool : "info");
  // The phone being looked at: its own choice, never read from the batch ticks.
  const [inspectId, setInspectId] = useState<string | null>(desk.activeDevice?.id ?? null);
  const [checked, setChecked] = useTargets();
  const [rows, setRows] = useState<ResultRow[]>([]);
  const [confirm, setConfirm] = useState<RecoveryOp | "reboot" | "shutdown" | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (desk.focusTool && TABS.some((item) => item.id === desk.focusTool)) setTab(desk.focusTool);
  }, [desk.focusTool]);

  // "Device Information" from a phone's menu picks that phone. Set while rendering, not in an effect.
  const activeId = desk.activeDevice?.id ?? null;
  const [seenActiveId, setSeenActiveId] = useState(activeId);
  if (activeId !== seenActiveId) {
    setSeenActiveId(activeId);
    if (activeId) setInspectId(activeId);
  }

  // The tweaks are Android settings; Reconnect video is for iPhones too.
  const listed = tab === "tweaks" ? androidPhones(desk.devices) : desk.devices;
  const ticked = picked(listed, checked);
  const targets = confirm ? ticked.filter((device) => canDo(confirm, device)) : ticked;
  const leftOut = leftOutLine(ticked.filter((device) => !targets.includes(device)));
  const onlyIphones = ticked.length > 0 && ticked.every(isIphone);
  const phones = phoneCount(targets);
  const displayNote = confirm === "reboot" || confirm === "shutdown" ? displayWarning(confirm, targets) : null;

  function ask(op: NonNullable<typeof confirm>) {
    if (ticked.length > 0) setConfirm(op);
    else setRows([{ deviceId: "none", deviceName: "No phone", state: "skipped", detail: "Tick at least one phone first." }]);
  }

  async function run(op: NonNullable<typeof confirm>) {
    setBusy(true);
    try {
      const response = await devicesClient.runCommand(targets, op);
      setRows(rowsFromCommand(desk.devices, new Set(targets.map((device) => device.id)), response.results));
    } catch (error) {
      setRows([
        {
          deviceId: "error",
          deviceName: "Request",
          state: "error",
          detail: error instanceof Error ? error.message : "Failed",
        },
      ]);
    } finally {
      setBusy(false);
      setConfirm(null);
    }
  }

  return (
    <PanelFrame title="Device management" panel="manage" clean description="Inspect one phone, act on several, and connect phones over Wi-Fi.">
      <div className="flex flex-wrap gap-2">
        {(desk.devices.some((d) => d.platform === "ios") ? TABS : ANDROID_TABS).map((item) => (
          <button
            key={item.id}
            type="button"
            aria-pressed={tab === item.id}
            className="pc-toggle pc-toggle-md px-3 text-sm"
            onClick={() => setTab(item.id)}
          >
            {item.label}
          </button>
        ))}
      </div>
      <div className="flex flex-col gap-4">
        {BATCH_TABS.has(tab) && (
          <div className="rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)] p-4" data-batch-select>
            <p className="mb-2 t-heading text-[var(--pc-ink)]">Batch selected ({ticked.length})</p>
            <TargetChecks devices={listed} checked={checked} onChange={setChecked} />
          </div>
        )}
        <div className="flex flex-col gap-3">
          {tab === "actions" && (
            <div className="flex flex-wrap items-center gap-2">
              {ACTIONS.map((item) => (
                <Action key={item.op} label={item.label} disabled={busy || (onlyIphones && item.op !== "reconnect")} onClick={() => ask(item.op)} />
              ))}
              {onlyIphones && (
                <p className="w-full text-meta text-[var(--pc-muted)]" data-actions-iphone>
                  An iPhone can only be reconnected from here. The other actions are for Android phones.
                </p>
              )}
            </div>
          )}
          {tab === "actions" && !onlyIphones && <ForcePortraitBatch chosen={ticked} onRows={setRows} />}
          {tab === "info" && (
            <DeviceInformation devices={desk.devices} inspectedId={inspectId} onPick={setInspectId} onShizuku={() => setTab("tweaks")} />
          )}
          {tab === "wireless" && (
            <section className="flex flex-col gap-2 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)] p-4" data-connection-section>
              <h3 className="t-heading text-[var(--pc-ink)]">Wireless ADB</h3>
              <p className="text-xs text-[var(--pc-muted)]">Pair, connect and disconnect phones over Wi-Fi.</p>
              <WirelessAdb initialOpen />
            </section>
          )}
          {tab === "tweaks" && <PhoneTweaksPanel devices={ticked} />}
          {tab === "iphone" && <IosPhonesCard />}
          <ResultList rows={rows} />
          <RecoveryList />
        </div>
      </div>
      {(confirm === "reconnect" || confirm === "restartAdb") && (
        <RecoveryDialog
          reconnect={confirm === "reconnect" ? targets : undefined}
          restartAdb={confirm === "restartAdb" ? targets : undefined}
          leftOut={leftOut}
          busy={busy}
          onCancel={() => setConfirm(null)}
          onConfirm={() => void run(confirm)}
        />
      )}
      {(confirm === "reboot" || confirm === "shutdown") && (
        <ConfirmDialog
          title={
            confirm === "reboot"
              ? phones > 1
                ? `Reboot ${phones} devices?`
                : "Reboot Device?"
              : phones > 1
                ? `Shut down ${phones} devices?`
                : "Shut down device?"
          }
          body={
            <div className="flex flex-col gap-2">
              <p>
                {targets.map((device) => device.name).join(", ") || "No devices selected"}
              </p>
              {displayNote && <p>{displayNote}</p>}
              {leftOut && <p>{leftOut}</p>}
              {phones > 1 && (
                <p className="text-[var(--pc-warn)]">
                  This affects every checked phone. It cannot be undone from here.
                </p>
              )}
            </div>
          }
          confirmLabel={confirm === "reboot" ? "Reboot" : "Shutdown"}
          requirePhrase={phones > 1 ? confirm : undefined}
          busy={busy}
          onCancel={() => setConfirm(null)}
          onConfirm={() => void run(confirm)}
        />
      )}
    </PanelFrame>
  );
}

function Action({
  label,
  on,
  onClick,
  disabled,
}: {
  label: string;
  /** The one phone it is for, said by a screen reader. */
  on?: string;
  onClick: () => void;
  disabled?: boolean;
}) {
  return (
    <button
      type="button"
      aria-label={on ? `${label}: ${on}` : undefined}
      disabled={disabled}
      onClick={onClick}
      className="h-11 rounded-lg border border-[var(--pc-line)] bg-[var(--pc-panel)] px-3 text-sm disabled:opacity-60"
    >
      {label}
    </button>
  );
}

function RecoveryList() {
  const desk = useDesk();
  const offline = desk.devices.filter((device) => device.status !== "online");
  // What each recovery button did, per phone: it used to be fired and forgotten.
  const [notes, setNotes] = useState<Record<string, string>>({});
  const [busyId, setBusyId] = useState<string | null>(null);
  const recover = async (device: Device, op: "reconnect" | "restartAdb") => {
    setBusyId(device.id);
    try {
      const response = await devicesClient.runCommand([device], op);
      const failed = response.results.find((r) => !r.ok);
      setNotes((prev) => ({ ...prev, [device.id]: failed ? failed.error || "Failed" : `${RECOVERY[op].label}: sent.` }));
    } catch (error) {
      setNotes((prev) => ({ ...prev, [device.id]: error instanceof Error ? error.message : "Request failed" }));
    } finally {
      setBusyId(null);
    }
  };
  if (offline.length === 0) return null;
  return (
    <div className="flex flex-col gap-2">
      {offline.map((device) => (
        <article
          key={device.id}
          data-recovery={device.id}
          className="rounded-xl border border-[var(--pc-warn)]/40 bg-[var(--pc-warn-soft)] p-3"
        >
          <p className="flex items-center gap-2 font-display text-sm font-semibold text-[var(--pc-warn)]">
            <TriangleAlert className="size-4 shrink-0" strokeWidth={1.5} aria-hidden />
            {device.name} offline
          </p>
          <p className="mt-1 text-xs text-[var(--pc-muted)]">
            Last seen: {formatSeen(desk.lastSeen[device.id])}
          </p>
          <div className="mt-2 flex flex-wrap gap-2">
            {/* This phone is offline: there is nothing running on it to interrupt, so these do not ask. */}
            <Action label={RECOVERY.reconnect.label} on={device.name} disabled={busyId === device.id} onClick={() => void recover(device, "reconnect")} />
            {canDo("restartAdb", device) && (
              <Action label={RECOVERY.restartAdb.label} on={device.name} disabled={busyId === device.id} onClick={() => void recover(device, "restartAdb")} />
            )}
            <Action label="View logs" on={device.name} onClick={() => desk.open("developer", "logs", device.id)} />
          </div>
          {notes[device.id] && <p className="mt-1 text-xs text-[var(--pc-muted)]">{notes[device.id]}</p>}
        </article>
      ))}
    </div>
  );
}

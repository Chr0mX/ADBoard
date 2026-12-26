"use client";

import { TriangleAlert } from "lucide-react";
import { useEffect, useState } from "react";
import { devicesClient } from "@/lib/api/client";
import { WirelessAdb } from "@/components/adboard/wireless-adb";
import { PhoneTweaksPanel } from "@/components/adboard/desk/phone-tweaks";
import { IosPhonesCard } from "@/components/adboard/desk/ios-phones-card";
import type { Device } from "@/lib/devices/types";
import { useDesk } from "@/components/adboard/desk/desk-context";
import {
  ConfirmDialog,
  EmptyState,
  PanelFrame,
  ResultList,
  TargetChecks,
  formatSeen,
  picked,
  rowsFromCommand,
  useChecked,
  type ResultRow,
} from "@/components/adboard/desk/bits";
import { sentenceCase } from "@/lib/utils";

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

export function ManagePanel() {
  const desk = useDesk();
  const [tab, setTab] = useState(desk.focusTool && TABS.some((item) => item.id === desk.focusTool) ? desk.focusTool : "info");
  // The phone being looked at: its own choice, never read from the batch ticks.
  const [inspectId, setInspectId] = useState<string | null>(desk.activeDevice?.id ?? null);
  const [checked, setChecked] = useChecked(desk.devices, desk.targets.length ? desk.targets : desk.devices.filter((d) => d.id === desk.activeDevice?.id));
  const [rows, setRows] = useState<ResultRow[]>([]);
  const [confirm, setConfirm] = useState<"reboot" | "shutdown" | null>(null);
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
  const inspected = desk.devices.find((device) => device.id === inspectId) ?? desk.activeDevice ?? desk.devices[0] ?? null;

  const targets = picked(desk.devices, checked);

  async function run(op: string, arg?: string, arg2?: string) {
    if (targets.length === 0) {
      setRows([{ deviceId: "none", deviceName: "No phone", state: "skipped", detail: "Tick at least one phone first." }]);
      setConfirm(null);
      return;
    }
    setBusy(true);
    try {
      const response = await devicesClient.runCommand(targets, op, arg, arg2);
      setRows(rowsFromCommand(desk.devices, checked, response.results));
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
            <p className="mb-2 t-heading text-[var(--pc-ink)]">Batch selected ({targets.length})</p>
            <TargetChecks devices={desk.devices} checked={checked} onChange={setChecked} />
          </div>
        )}
        <div className="flex flex-col gap-3">
          {tab === "actions" && (
            <div className="flex flex-wrap gap-2">
              <Action label="Reconnect" disabled={busy} onClick={() => void run("reconnect")} />
              <Action label="Restart ADB" disabled={busy} onClick={() => void run("restartAdb")} />
              <Action label="Reboot" disabled={busy} onClick={() => setConfirm("reboot")} />
              <Action label="Shutdown" disabled={busy} onClick={() => setConfirm("shutdown")} />
            </div>
          )}
          {tab === "info" && (
            <div className="grid min-w-0 gap-3 lg:grid-cols-[14rem_minmax(0,1fr)]">
              <DeviceRail devices={desk.devices} inspected={inspected} onPick={setInspectId} />
              <InfoPanel key={inspected?.id ?? "none"} device={inspected} />
            </div>
          )}
          {tab === "wireless" && (
            <section className="flex flex-col gap-2 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)] p-4" data-connection-section>
              <h3 className="t-heading text-[var(--pc-ink)]">Wireless ADB</h3>
              <p className="text-xs text-[var(--pc-muted)]">Pair, connect and disconnect phones over Wi-Fi.</p>
              <WirelessAdb initialOpen />
            </section>
          )}
          {tab === "tweaks" && <PhoneTweaksPanel devices={targets} />}
          {tab === "iphone" && <IosPhonesCard />}
          <ResultList rows={rows} />
          <RecoveryList />
        </div>
      </div>
      {confirm && (
        <ConfirmDialog
          title={
            confirm === "reboot"
              ? targets.length > 1
                ? `Reboot ${targets.length} devices?`
                : "Reboot Device?"
              : targets.length > 1
                ? `Shut down ${targets.length} devices?`
                : "Shut down device?"
          }
          body={
            <div className="flex flex-col gap-2">
              <p>
                {targets.map((device) => device.name).join(", ") || "No devices selected"}
              </p>
              {targets.length > 1 && (
                <p className="text-[var(--pc-warn)]">
                  This affects every checked phone. It cannot be undone from here.
                </p>
              )}
            </div>
          }
          confirmLabel={confirm === "reboot" ? "Reboot" : "Shutdown"}
          requirePhrase={targets.length > 1 ? confirm : undefined}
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
  onClick,
  disabled,
}: {
  label: string;
  onClick: () => void;
  disabled?: boolean;
}) {
  return (
    <button
      type="button"
      disabled={disabled}
      onClick={onClick}
      className="h-11 rounded-lg border border-[var(--pc-line)] bg-[var(--pc-panel)] px-3 text-sm disabled:opacity-60"
    >
      {label}
    </button>
  );
}

function DeviceRail({ devices, inspected, onPick }: { devices: Device[]; inspected: Device | null; onPick: (id: string) => void }) {
  if (devices.length === 0) return null;
  return (
    <ul className="flex gap-2 overflow-x-auto pb-1 lg:flex-col lg:overflow-visible" aria-label="Phone to inspect" data-device-rail>
      {devices.map((device) => (
        <li key={device.id} className="shrink-0">
          <button
            type="button"
            aria-pressed={inspected?.id === device.id}
            onClick={() => onPick(device.id)}
            data-inspect={device.id}
            className="pc-toggle pc-toggle-md w-full min-w-40 flex-col !items-start px-3 py-1 text-left"
          >
            <span className="text-sm">{device.name}</span>
            <span className={`text-meta ${device.status === "online" ? "text-[var(--pc-signal)]" : "text-[var(--pc-warn)]"}`}>
              {sentenceCase(device.status)}
            </span>
          </button>
        </li>
      ))}
    </ul>
  );
}

function InfoPanel({ device }: { device: Device | null }) {
  const [extra, setExtra] = useState<string>("");
  useEffect(() => {
    // A phone that is not connected cannot be asked: its last known details are shown.
    if (!device || device.status !== "online") return;
    let cancel = false;
    void devicesClient
      .runCommand([device], "info")
      .then((response) => {
        if (!cancel) setExtra(response.results[0]?.output || response.results[0]?.error || "");
      })
      .catch((error: unknown) => {
        if (!cancel) setExtra(error instanceof Error ? error.message : "info failed");
      });
    return () => {
      cancel = true;
    };
  }, [device]);

  if (!device) return <EmptyState title="No phones">Connect a phone by USB, or add one in the Wireless tab.</EmptyState>;
  const fields = parseInfo(extra);
  const rows: Array<[string, string]> = [
    ["Name", device.name],
    ["Model", fields.model || device.model],
    [device.platform === "ios" ? "iOS" : "Android", fields.android || device.androidVersion],
    ["Serial", device.serial],
    ["Resolution", `${device.resolution.width} × ${device.resolution.height}`],
    ["Refresh Rate", device.fps ? `${device.fps} Hz` : "—"],
    ["Battery", fields.level ? `${fields.level}%` : device.battery != null ? `${device.battery}%` : "—"],
    ["Temperature", fields.temperature || (device.temperatureC != null ? `${device.temperatureC}°C` : "—")],
    ["Storage", fields.storage || "—"],
    ["RAM", fields.ram || "—"],
    ["Connection", device.connection === "usb" ? "USB" : "Network"],
    ["Host", device.host],
    ["ADB", device.status === "online" ? "Connected" : device.status],
  ];
  return (
    <div className="flex min-w-0 flex-col gap-2 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)] p-4">
      <h3 className="t-heading text-[var(--pc-ink)]" data-inspecting>
        Inspecting: {device.name}
      </h3>
      {device.status !== "online" && (
        <p className="text-xs text-[var(--pc-warn)]">This phone is {device.status}: these are its last known details.</p>
      )}
    <dl data-device-info className="grid grid-cols-[8rem_minmax(0,1fr)] gap-y-1 text-sm">
      {rows.map(([label, value]) => (
        <div key={label} className="contents">
          <dt className="text-[var(--pc-muted)]">{label}</dt>
          <dd className="font-mono text-xs text-[var(--pc-ink)]">{value}</dd>
        </div>
      ))}
    </dl>
    </div>
  );
}

function parseInfo(text: string) {
  const fields: Record<string, string> = {};
  for (const line of text.split("\n")) {
    const [key, ...rest] = line.split(":");
    if (!key || rest.length === 0) continue;
    fields[key.trim().toLowerCase()] = rest.join(":").trim();
  }
  const temp = fields.temperature;
  return {
    model: fields.model,
    android: fields.android || fields.ios,
    level: fields.level,
    temperature: temp ? `${(Number(temp) / 10).toFixed(0)}°C` : "",
    storage: fields.storage,
    ram: fields.ram,
  };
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
      setNotes((prev) => ({ ...prev, [device.id]: failed ? failed.error || "Failed" : op === "reconnect" ? "Reconnect sent." : "ADB restart sent." }));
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
            <Action label="Reconnect" disabled={busyId === device.id} onClick={() => void recover(device, "reconnect")} />
            <Action label="Restart ADB" disabled={busyId === device.id} onClick={() => void recover(device, "restartAdb")} />
            <Action label="View logs" onClick={() => desk.open("developer", "logs", device.id)} />
          </div>
          {notes[device.id] && <p className="mt-1 text-xs text-[var(--pc-muted)]">{notes[device.id]}</p>}
        </article>
      ))}
    </div>
  );
}

"use client";

import { useEffect, useState } from "react";
import { devicesClient } from "@/lib/api/client";
import type { Device } from "@/lib/devices/types";
import { AndroidPhonesOnly, useDesk } from "@/components/adboard/desk/desk-context";
import { DeveloperDiagnostics } from "@/components/adboard/desk/developer-diagnostics";
import { LogcatView } from "@/components/adboard/desk/logcat-view";
import {
  IphonesLeftOut,
  PanelFrame,
  PrimaryButton,
  ResultList,
  TargetChecks,
  TextField,
  picked,
  rowsFromCommand,
  useTargets,
  type ResultRow,
} from "@/components/adboard/desk/bits";

const HISTORY_KEY = "adboard-shell-history";

function readHistory(): string[] {
  try {
    const raw = localStorage.getItem(HISTORY_KEY);
    const parsed = raw ? (JSON.parse(raw) as string[]) : [];
    return Array.isArray(parsed) ? parsed : [];
  } catch {
    return [];
  }
}

/** The shell, logcat and diagnostics need adb, so they list Android phones; the session logs are for every phone. */
export function DeveloperPanel() {
  const { devices } = useDesk();
  return (
    <AndroidPhonesOnly>
      <DeveloperTabs everyPhone={devices} />
    </AndroidPhonesOnly>
  );
}

function DeveloperTabs({ everyPhone }: { everyPhone: Device[] }) {
  const desk = useDesk();
  const [tab, setTab] = useState(
    desk.focusTool === "logs" || desk.focusTool === "info" || desk.focusTool === "logcat" ? desk.focusTool : "shell",
  );
  const [checked, setChecked] = useTargets();
  const [command, setCommand] = useState("pm list packages");
  const [history, setHistory] = useState<string[]>([]);
  const [rows, setRows] = useState<ResultRow[]>([]);
  const [log, setLog] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    setHistory(readHistory());
  }, []);

  useEffect(() => {
    if (desk.focusTool === "logs" || desk.focusTool === "shell" || desk.focusTool === "info" || desk.focusTool === "logcat") {
      setTab(desk.focusTool);
    }
  }, [desk.focusTool]);

  async function run() {
    const targets = picked(desk.devices, checked);
    if (!command.trim()) return;
    if (targets.length === 0) {
      setRows([{ deviceId: "none", deviceName: "No phone", state: "skipped", detail: "Tick at least one phone first." }]);
      return;
    }
    setBusy(true);
    const nextHistory = [command, ...history.filter((item) => item !== command)].slice(0, 40);
    setHistory(nextHistory);
    try {
      localStorage.setItem(HISTORY_KEY, JSON.stringify(nextHistory));
    } catch {
      // private mode: the history just is not kept
    }
    try {
      const response = await devicesClient.runCommand(targets, "shell", command);
      const next = rowsFromCommand(desk.devices, checked, response.results);
      setRows(next);
      setLog((prev) => [
        `$ ${command}`,
        ...next.map((row) => `${row.deviceName} ${row.state === "ok" ? "✓" : row.state === "skipped" ? "—" : "✕"} ${row.detail ?? ""}`),
        ...prev,
      ].slice(0, 80));
    } catch (error) {
      setRows([
        {
          deviceId: "shell",
          deviceName: "Shell",
          state: "error",
          detail: error instanceof Error ? error.message : "Failed",
        },
      ]);
    } finally {
      setBusy(false);
    }
  }

  return (
    <PanelFrame title="Developer" panel="developer" clean description="Run an ADB shell command, follow logcat, read session logs and runtime diagnostics.">
      <div className="flex flex-wrap gap-2">
        {(
          [
            ["shell", "ADB Shell"],
            ["logcat", "Logcat"],
            ["logs", "Logs"],
            ["info", "Diagnostics"],
          ] as const
        ).map(([id, label]) => (
          <button
            key={id}
            type="button"
            aria-pressed={tab === id}
            className="pc-toggle pc-toggle-md px-3 text-sm"
            onClick={() => setTab(id)}
          >
            {label}
          </button>
        ))}
      </div>
      {tab === "shell" && (
        <form
          className="flex flex-col gap-3 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)] p-4"
          data-shell
          onSubmit={(event) => {
            event.preventDefault();
            void run();
          }}
        >
          <TextField label="Command" value={command} onChange={setCommand} placeholder="dumpsys battery" />
          <label className="text-sm">
            History
            <select
              className="mt-1 h-11 w-full rounded-lg border px-2 font-mono text-xs"
              value=""
              onChange={(event) => {
                if (event.target.value) setCommand(event.target.value);
              }}
            >
              <option value="">Recent commands</option>
              {history.map((item) => (
                <option key={item} value={item}>
                  {item}
                </option>
              ))}
            </select>
          </label>
          <TargetChecks devices={desk.devices} checked={checked} onChange={setChecked} />
          <PrimaryButton type="submit" disabled={busy} className="self-start px-6">
            Run
          </PrimaryButton>
          <ResultList rows={rows} />
          <pre data-shell-log className="overflow-x-auto rounded-xl border border-[var(--pc-line)] bg-[var(--pc-frame)] p-3 font-mono text-xs text-[var(--pc-ink)]">
            {log.join("\n") || "$"}
          </pre>
        </form>
      )}
      {tab === "logcat" && (
        <>
          <IphonesLeftOut />
          <LogcatView devices={desk.devices} preferred={desk.activeDevice} />
        </>
      )}
      {tab === "logs" && (
        <ul data-session-logs className="flex flex-col gap-2 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)] p-4 font-mono text-xs">
          {everyPhone.map((device) => {
            const session = desk.sessions.get(device.serial);
            return (
              <li key={device.id} className="rounded-lg border border-[var(--pc-line)] p-2">
                <span className="font-semibold">{device.name}</span> {session?.stream ?? device.status}
                <p className="text-[var(--pc-muted)]">{session?.note || "No session note yet."}</p>
              </li>
            );
          })}
        </ul>
      )}
      {tab === "info" && (
        <DeveloperDiagnostics
          devices={desk.devices}
          preferred={desk.activeDevice}
          onHardware={(id) => desk.open("manage", "info", id)}
        />
      )}
    </PanelFrame>
  );
}

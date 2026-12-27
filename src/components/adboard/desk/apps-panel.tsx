"use client";

import { Plus } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { devicesClient } from "@/lib/api/client";
import { AppIcon } from "@/components/adboard/app-icon";
import type { Device } from "@/lib/devices/types";
import { updateLibrary, useLibrary, type AppShortcut } from "@/lib/desk/store";
import { categoriesOf } from "@/lib/desk/apps";
import { AppEditor } from "@/components/adboard/desk/app-editor";
import { AppControls } from "@/components/adboard/desk/app-controls";
import { useDesk } from "@/components/adboard/desk/desk-context";
import {
  ConfirmDialog,
  PanelFrame,
  PrimaryButton,
  EmptyState,
  ResultList,
  TargetChecks,
  TextField,
  picked,
  rowsFromCommand,
  useTargets,
  type ResultRow,
} from "@/components/adboard/desk/bits";

export function AppsPanel() {
  const desk = useDesk();
  const library = useLibrary();
  const initial =
    desk.focusTool === "install" || desk.focusTool === "packages" || desk.focusTool === "controls" ? desk.focusTool : "launcher";
  const [tab, setTab] = useState(initial);
  const [checked, setChecked] = useTargets();
  const [rows, setRows] = useState<ResultRow[]>([]);
  // Adding an app: the section's Add button passes that category on.
  const [adding, setAdding] = useState<{ group?: string } | null>(null);
  const [editing, setEditing] = useState<AppShortcut | null>(null);

  useEffect(() => {
    if (desk.focusTool === "install" || desk.focusTool === "packages" || desk.focusTool === "launcher" || desk.focusTool === "controls") {
      setTab(desk.focusTool);
    }
  }, [desk.focusTool]);

  // Games, Media, Tools, Custom, then any category the user made.
  const groups = useMemo(() => categoriesOf(library.apps), [library.apps]);

  const targets = picked(desk.devices, checked);
  const online = desk.devices.filter((device) => device.status === "online");
  const iconSerial = (desk.activeDevice?.status === "online" ? desk.activeDevice : online[0])?.serial ?? null;

  const [deleting, setDeleting] = useState<AppShortcut | null>(null);

  async function launch(app: AppShortcut, devices = targets) {
    if (devices.length === 0) {
      setRows([{ deviceId: "none", deviceName: "No phone", state: "skipped", detail: "Tick at least one online phone first." }]);
      return;
    }
    const activity = [app.activity, app.arguments].filter(Boolean).join(" ");
    try {
      const response = await devicesClient.runCommand(devices, "launch", app.packageName, activity || undefined);
      setRows(rowsFromCommand(desk.devices, new Set(devices.map((device) => device.id)), response.results));
    } catch (error) {
      setRows([{ deviceId: "launch", deviceName: app.name, state: "error", detail: error instanceof Error ? error.message : "Launch failed" }]);
    }
  }

  async function launchGroup(group: string) {
    const apps = library.apps.filter((app) => (app.group || "Custom") === group);
    if (targets.length === 0) {
      setRows([{ deviceId: "none", deviceName: "No phone", state: "skipped", detail: "Tick at least one online phone first." }]);
      return;
    }
    const merged: ResultRow[] = [];
    for (const app of apps) {
      try {
      const response = await devicesClient.runCommand(
        targets,
        "launch",
        app.packageName,
        [app.activity, app.arguments].filter(Boolean).join(" ") || undefined,
      );
      merged.push(...rowsFromCommand(targets, checked, response.results).map((row) => ({
        ...row,
        deviceId: `${row.deviceId}-${app.id}`,
        detail: `${app.name} ${row.detail ?? ""}`.trim(),
      })));
      } catch (error) {
        merged.push({ deviceId: `launch-${app.id}`, deviceName: app.name, state: "error", detail: error instanceof Error ? error.message : "Launch failed" });
      }
    }
    setRows(merged);
  }

  return (
    <PanelFrame title="Apps" panel="apps" clean>
      {deleting && (
        <ConfirmDialog
          title="Delete this app button?"
          body={`${deleting.name} is removed from your saved apps (the app on the phones is not touched).`}
          confirmLabel="Delete"
          onCancel={() => setDeleting(null)}
          onConfirm={() => {
            const id = deleting.id;
            setDeleting(null);
            updateLibrary((library) => ({ ...library, apps: library.apps.filter((item) => item.id !== id) }));
          }}
        />
      )}
      <div className="flex flex-wrap gap-2">
        {(
          [
            ["launcher", "Launcher"],
            ["install", "Install APK"],
            ["packages", "Packages"],
            ["controls", "Controls"],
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

      {tab === "launcher" && (
        <div className="flex flex-col gap-4">
          <div className="flex items-center justify-between gap-2">
            <p className="text-sm text-[var(--pc-muted)]">Your saved apps, by category. Scan a phone to pick apps, or enter a package by hand.</p>
            <button type="button" className="pc-toggle pc-toggle-md shrink-0" onClick={() => setAdding({})} data-add-app-header>
              Add app
            </button>
          </div>
          {library.apps.length === 0 && (
            <EmptyState title="No apps saved yet" action={<button type="button" className="pc-toggle pc-toggle-md" onClick={() => setAdding({})}>Add app</button>}>
              Save an app here to launch it on one phone or on all of them with one tap.
            </EmptyState>
          )}
          {groups.map((group) => {
            const apps = library.apps.filter((app) => (app.group || "Custom") === group);
            return (
              <section key={group} className="rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)] p-4">
                <div className="mb-2 flex items-center justify-between gap-2">
                  <h3 className="t-heading">{group}</h3>
                  <div className="flex items-center gap-1">
                    <button type="button" className="pc-toggle pc-toggle-sm h-9 px-3 text-sm" aria-label={`Add app to ${group}`} onClick={() => setAdding({ group })} data-add-app-in={group}>
                      Add app
                    </button>
                    {apps.length > 0 && (
                      <button type="button" className="pc-toggle pc-toggle-sm h-9 px-3 text-sm" aria-label={`Launch group ${group}`} onClick={() => void launchGroup(group)}>
                        Launch group
                      </button>
                    )}
                  </div>
                </div>
                <div className="grid grid-cols-2 gap-2 sm:grid-cols-3">
                  {apps.map((app) => (
                    <article key={app.id} data-app-shortcut={app.name} className="rounded-xl border border-[var(--pc-line)] bg-[var(--pc-paper)] p-3">
                      <p className="flex items-center gap-1.5 text-sm font-semibold">
                        <AppIcon icon={app.icon} name={app.name} packageName={app.packageName} serial={iconSerial} />
                        <span className="min-w-0 truncate">{app.name}</span>
                      </p>
                      <p className="truncate font-mono text-meta text-[var(--pc-muted)]">{app.packageName}</p>
                      <div className="mt-2 flex flex-wrap gap-1">
                        <Mini label="Launch" name={`Launch ${app.name}`} onClick={() => void launch(app)} />
                        <Mini label="All" name={`Launch ${app.name} on all online phones`} onClick={() => void launch(app, online)} />
                        <Mini label="Edit" name={`Edit ${app.name}`} onClick={() => setEditing(app)} />
                        <Mini label="Delete" name={`Delete ${app.name}`} onClick={() => setDeleting(app)} />
                      </div>
                    </article>
                  ))}
                  {group === "Custom" && (
                    <button
                      type="button"
                      data-add-app
                      aria-label="Add app to Custom, at the end"
                      className="flex min-h-24 items-center justify-center gap-2 rounded-xl border border-dashed border-[var(--pc-line)] text-sm"
                      onClick={() => setAdding({ group: "Custom" })}
                    >
                      <Plus className="size-4 text-[var(--pc-muted)]" strokeWidth={1.5} aria-hidden />
                      Add app
                    </button>
                  )}
                </div>
              </section>
            );
          })}
          <TargetChecks devices={desk.devices} checked={checked} onChange={setChecked} />
          <ResultList rows={rows} />
        </div>
      )}

      {tab === "install" && (
        <InstallBox devices={desk.devices} checked={checked} onChange={setChecked} onDone={setRows} rows={rows} />
      )}

      {tab === "packages" && (
        <PackageOps
          devices={desk.devices}
          checked={checked}
          onChange={setChecked}
          scanDevice={desk.activeDevice}
          onDone={setRows}
          rows={rows}
        />
      )}

      {tab === "controls" && <AppControls devices={desk.devices} checked={checked} onChecked={setChecked} />}

      {(adding || editing) && (
        <AppEditor
          devices={desk.devices}
          initial={editing}
          defaultGroup={adding?.group}
          onClose={() => {
            setAdding(null);
            setEditing(null);
          }}
        />
      )}
    </PanelFrame>
  );
}

/** `name`: what a screen reader says, with the app in it. */
function Mini({ label, name, onClick }: { label: string; name: string; onClick: () => void }) {
  return (
    <button type="button" className="pc-toggle pc-toggle-sm h-9 px-3 text-xs" aria-label={name} onClick={onClick}>
      {label}
    </button>
  );
}

function InstallBox({
  devices,
  checked,
  onChange,
  onDone,
  rows,
}: {
  devices: Device[];
  checked: Set<string>;
  onChange: (next: Set<string>) => void;
  onDone: (rows: ResultRow[]) => void;
  rows: ResultRow[];
}) {
  const [file, setFile] = useState<File | null>(null);
  const [busy, setBusy] = useState(false);
  const targets = picked(devices, checked);

  return (
    <div className="flex flex-col gap-3">
      <label
        data-apk-drop
        className="flex min-h-28 cursor-pointer flex-col items-center justify-center rounded-xl border border-dashed border-[var(--pc-line)] p-4 text-sm"
        onDragOver={(event) => event.preventDefault()}
        onDrop={(event) => {
          event.preventDefault();
          const next = event.dataTransfer.files[0];
          if (next) setFile(next);
        }}
      >
        {file ? file.name : "Drag an APK into the UI"}
        <input
          type="file"
          accept=".apk"
          className="sr-only"
          onChange={(event) => setFile(event.target.files?.[0] ?? null)}
        />
      </label>
      <TargetChecks devices={devices} checked={checked} onChange={onChange} />
      <PrimaryButton
        disabled={!file || busy || targets.length === 0}
        onClick={() => {
          if (!file) return;
          setBusy(true);
          void devicesClient
            .installApk(targets.length > 1 ? "multi" : "selected", targets, file)
            .then((result) => {
              const fromInstall: ResultRow[] = devices.map((device) => {
                if (!checked.has(device.id)) {
                  return { deviceId: device.id, deviceName: device.name, state: "skipped", detail: "Skipped" };
                }
                const row = result.targets.find((target) => target.deviceId === device.id);
                const ok = row?.inject === "ok" || row?.inject === "stub";
                return {
                  deviceId: device.id,
                  deviceName: device.name,
                  state: ok ? "ok" : "error",
                  detail: ok ? "Installed" : row?.detail || "Failed",
                };
              });
              onDone(fromInstall);
            })
            .catch((error: unknown) => {
              onDone([
                {
                  deviceId: "install",
                  deviceName: "Install",
                  state: "error",
                  detail: error instanceof Error ? error.message : "Failed",
                },
              ]);
            })
            .finally(() => setBusy(false));
        }}
      >
        INSTALL
      </PrimaryButton>
      <ResultList rows={rows} />
    </div>
  );
}

function PackageOps({
  devices,
  checked,
  onChange,
  scanDevice,
  onDone,
  rows,
}: {
  devices: Device[];
  checked: Set<string>;
  onChange: (next: Set<string>) => void;
  scanDevice: Device | null;
  onDone: (rows: ResultRow[]) => void;
  rows: ResultRow[];
}) {
  const [pkg, setPkg] = useState("");
  const [confirm, setConfirm] = useState<null | "uninstall" | "forceStop" | "clearData">(null);
  const [busy, setBusy] = useState(false);
  const targets = picked(devices, checked);
  const blocked = busy || targets.length === 0 || pkg.trim() === "";

  async function run(op: "uninstall" | "launch" | "forceStop" | "clearData") {
    setBusy(true);
    try {
      const response = await devicesClient.runCommand(targets, op, pkg.trim());
      onDone(rowsFromCommand(devices, checked, response.results));
    } catch (error) {
      onDone([
        {
          deviceId: op,
          deviceName: op,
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
    <div className="flex flex-col gap-3">
      <TextField label="Package (for example com.example.app)" value={pkg} onChange={setPkg} />
      {scanDevice && (
        <button
          type="button"
          className="h-11 self-start text-sm text-[var(--pc-accent)]"
          onClick={() => {
            void devicesClient
              .runCommand([scanDevice], "packages")
              .then((response) => {
                const line = response.results[0]?.output
                  ?.split("\n")
                  .map((item) => item.replace(/^package:/, "").trim())
                  .find(Boolean);
                if (line) setPkg(line);
              })
              .catch((error) =>
                onDone([{ deviceId: "scan", deviceName: scanDevice.name, state: "error", detail: error instanceof Error ? error.message : "Scan failed" }]),
              );
          }}
        >
          Scan {scanDevice.name}
        </button>
      )}
      <TargetChecks devices={devices} checked={checked} onChange={onChange} />
      <div className="flex flex-wrap gap-2">
        <PrimaryButton disabled={blocked} onClick={() => void run("launch")}>
          Launch
        </PrimaryButton>
        <button type="button" className="h-11 rounded-lg border px-3 text-sm" disabled={blocked} onClick={() => setConfirm("forceStop")}>
          Force Stop
        </button>
        <button type="button" className="h-11 rounded-lg border px-3 text-sm" disabled={blocked} onClick={() => setConfirm("uninstall")}>
          Uninstall
        </button>
        <button type="button" className="h-11 rounded-lg border px-3 text-sm" disabled={blocked} onClick={() => setConfirm("clearData")}>
          Clear Data
        </button>
      </div>
      {blocked && !busy && (
        <p className="text-xs text-[var(--pc-muted)]" data-package-hint>
          {targets.length === 0 ? "Tick at least one phone" : "Type a package name"} to use these buttons.
        </p>
      )}
      <ResultList rows={rows} />
      {confirm && (
        <ConfirmDialog
          title={
            confirm === "clearData" ? "Clear application data?" : confirm === "uninstall" ? "Uninstall this app?" : "Force stop this app?"
          }
          body={
            <>
              <p className="font-mono text-xs text-[var(--pc-ink)]">{pkg}</p>
              <p className="mt-2">
                On {targets.length} phone{targets.length === 1 ? "" : "s"}:{" "}
                {confirm === "clearData"
                  ? "this removes the application's local data."
                  : confirm === "uninstall"
                    ? "the app is removed."
                    : "the app is stopped and anything unsaved in it is lost."}
              </p>
            </>
          }
          confirmLabel={confirm === "clearData" ? "Clear Data" : confirm === "uninstall" ? "Uninstall" : "Force Stop"}
          busy={busy}
          onCancel={() => setConfirm(null)}
          onConfirm={() => void run(confirm)}
        />
      )}
    </div>
  );
}

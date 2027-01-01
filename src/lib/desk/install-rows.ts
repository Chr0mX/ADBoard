import type { Device, InstallBroadcast } from "@/lib/devices/types";

export interface InstallRow {
  deviceId: string;
  deviceName: string;
  state: "ok" | "error" | "skipped";
  detail: string;
}

/** One line per phone: installed, why not, or skipped because it was not ticked. */
export function installRows(devices: Device[], checked: ReadonlySet<string>, result: InstallBroadcast): InstallRow[] {
  return devices.map((device) => {
    const of = { deviceId: device.id, deviceName: device.name };
    if (!checked.has(device.id)) return { ...of, state: "skipped", detail: "Skipped" };
    const row = result.targets.find((target) => target.deviceId === device.id);
    const ok = row?.inject === "ok" || row?.inject === "stub";
    return { ...of, state: ok ? "ok" : "error", detail: ok ? "Installed" : row?.detail || "Failed" };
  });
}

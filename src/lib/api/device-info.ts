import { agentBaseUrl, agentFetch } from "@/lib/api/auth";
import { httpErrorMessage } from "@/lib/api/http-error";
import type { DeviceInfoSnapshot } from "@/lib/devices/device-info";

/** `null`: no agent, or an agent from before this page (the basic fields are still shown). */
async function get<T>(path: string): Promise<T | null> {
  const base = agentBaseUrl();
  if (base === null) return null;
  const res = await agentFetch(`${base}${path}`, { cache: "no-store" });
  const text = await res.text();
  if (res.status === 404 && !text.includes("No such phone")) return null;
  if (!res.ok) throw new Error(httpErrorMessage(res.status, text, `request failed: ${res.status}`));
  return JSON.parse(text) as T;
}

export const fetchDeviceInfo = (deviceId: string, refresh = false) =>
  get<DeviceInfoSnapshot>(`/api/devices/${encodeURIComponent(deviceId)}/info${refresh ? "?refresh=1" : ""}`);

/** Unplugged phones that still have a saved snapshot. */
export const fetchAbsentDevices = async () => (await get<DeviceInfoSnapshot[]>("/api/device-info")) ?? [];

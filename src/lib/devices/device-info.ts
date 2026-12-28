/** Device Management → Information without React: the agent's types and how each value reads. */

export interface InterfaceAddress {
  interface: string;
  address: string;
}

export interface DeviceNetwork {
  ipv4?: InterfaceAddress[];
  ipv6?: InterfaceAddress[];
  kind?: string | null;
  interface?: string | null;
  ssid?: string | null;
  rssiDbm?: number | null;
  frequencyMhz?: number | null;
  txMbps?: number | null;
  rxMbps?: number | null;
  gateway?: string | null;
  dns?: string[];
  mac?: string | null;
  macRandomized?: boolean | null;
  vpnActive?: boolean | null;
  vpnInterface?: string | null;
  carrier?: string | null;
}

export interface HardwareInfo {
  productCode?: string | null;
  chip?: string | null;
  cpu?: string | null;
  panelWidth?: number | null;
  panelHeight?: number | null;
  panelDensity?: number | null;
  rearCamera?: string | null;
  frontCamera?: string | null;
  batteryFullMah?: number | null;
}

export interface DeviceInfo {
  manufacturer?: string | null;
  /** What the hardware is. */
  model?: string | null;
  /** What the ROM calls the phone, only when that is another model. */
  romModel?: string | null;
  /** The model the ROM names does not fit the phone. */
  spoofed?: boolean;
  /** What the vendor partitions call it, when only they disagree with the ROM. */
  vendorModel?: string | null;
  /** What the specification database says the ROM's model should be. */
  modelCheck?: { model: string; name?: string | null; chip?: string | null; mismatches?: string[] } | null;
  /** Read from the kernel and drivers. */
  hardware?: HardwareInfo | null;
  androidRelease?: string | null;
  apiLevel?: number | null;
  securityPatch?: string | null;
  cpuAbi?: string | null;
  densityDpi?: number | null;
  locale?: string | null;
  timezone?: string | null;
  orientation?: string | null;
  rotationDeg?: number | null;
  wakefulness?: string | null;
  locked?: boolean | null;
  refreshRateHz?: number | null;
  batteryLevel?: number | null;
  chargingStatus?: string | null;
  powerSource?: string | null;
  batteryHealth?: string | null;
  voltageMv?: number | null;
  temperatureC?: number | null;
  ramTotalBytes?: number | null;
  ramUsedBytes?: number | null;
  storageTotalBytes?: number | null;
  storageUsedBytes?: number | null;
  uptimeSecs?: number | null;
  network?: DeviceNetwork | null;
  wirelessEndpoint?: string | null;
  shizuku?: string | null;
}

export interface DeviceInfoSnapshot {
  deviceId: string;
  name: string;
  model: string;
  serial: string;
  host: string;
  online: boolean;
  lastSeenMs?: number | null;
  info: DeviceInfo;
  error?: string | null;
}

export const DASH = "—";

const join = (parts: Array<string | null | undefined | false>, by = " · ") => parts.filter(Boolean).join(by) || DASH;

export function androidText(release: string | null | undefined, api?: number | null, patch?: string | null): string {
  const version = release ? `${release}${api ? ` (API ${api})` : ""}` : api ? `API ${api}` : null;
  return join([version, patch]);
}

export function formatBytes(bytes: number): string {
  const gb = bytes / 1024 ** 3;
  return gb >= 10 ? `${Math.round(gb)} GB` : `${gb.toFixed(1)} GB`;
}

export function usageText(used?: number | null, total?: number | null): string {
  return used == null || total == null || total <= 0 ? DASH : `${formatBytes(used)} / ${formatBytes(total)} used`;
}

export function chargingText(info: DeviceInfo): string | null {
  const { chargingStatus: status, powerSource: source } = info;
  if (status === "Charging") return source ? `Charging (${source})` : "Charging";
  // Plugged in but not charging still names the cable.
  return status ? (source && status !== "Discharging" ? `${status} (${source})` : status) : null;
}

export function batteryText(info: DeviceInfo, fallbackLevel?: number | null): string {
  const level = info.batteryLevel ?? fallbackLevel;
  return join([
    level != null ? `${level}%` : null,
    chargingText(info),
    info.batteryHealth,
    info.voltageMv != null ? `${(info.voltageMv / 1000).toFixed(2)} V` : null,
  ]);
}

export function orientationText(info: DeviceInfo): string {
  const name = info.orientation === "landscape" ? "Landscape" : info.orientation === "portrait" ? "Portrait" : null;
  return join([name, info.rotationDeg != null ? `${info.rotationDeg}°` : null]);
}

export function screenText(info: DeviceInfo): string {
  return join([info.wakefulness, info.locked == null ? null : info.locked ? "Locked" : "Unlocked"]);
}

export function uptimeText(seconds?: number | null): string {
  if (seconds == null) return DASH;
  const days = Math.floor(seconds / 86_400);
  const hours = Math.floor((seconds % 86_400) / 3600);
  const minutes = Math.floor((seconds % 3600) / 60);
  return days ? `${days} d ${hours} h` : hours ? `${hours} h ${minutes} min` : `${minutes} min`;
}

export function band(frequencyMhz?: number | null): string | null {
  if (!frequencyMhz) return null;
  if (frequencyMhz >= 5925) return "6 GHz";
  if (frequencyMhz >= 4900) return "5 GHz";
  return frequencyMhz >= 2400 && frequencyMhz <= 2500 ? "2.4 GHz" : null;
}

export function signalText(net: DeviceNetwork): string {
  return join([net.rssiDbm != null ? `${net.rssiDbm} dBm` : null, band(net.frequencyMhz)]);
}

export function linkSpeedText(net: DeviceNetwork): string {
  const { txMbps: tx, rxMbps: rx } = net;
  if (tx != null && rx != null) return tx === rx ? `${tx} / ${rx} Mbps` : `Tx ${tx} · Rx ${rx} Mbps`;
  return tx != null ? `Tx ${tx} Mbps` : rx != null ? `Rx ${rx} Mbps` : DASH;
}

const KINDS: Record<string, string> = { wifi: "Wi-Fi", ethernet: "Ethernet", cellular: "Cellular", offline: "Offline" };

export function networkTypeText(net: DeviceNetwork): string {
  return join([net.kind ? (KINDS[net.kind] ?? net.kind) : null, net.interface]);
}

export function macText(net: DeviceNetwork): string {
  if (!net.mac) return DASH;
  return net.macRandomized == null ? net.mac : `${net.mac} (${net.macRandomized ? "randomized" : "device"})`;
}

export function vpnText(net: DeviceNetwork): string {
  if (net.vpnActive == null) return DASH;
  return net.vpnActive ? `Active${net.vpnInterface ? ` (${net.vpnInterface})` : ""}` : "Not active";
}

/** Addresses of the interface in use first, then Ethernet if it is also up. */
export function ipv4Addresses(net: DeviceNetwork): InterfaceAddress[] {
  const all = net.ipv4 ?? [];
  return all.filter((a, i) => i === 0 || a.interface.startsWith("eth"));
}

export function relativeTime(then: number, now: number): string {
  const seconds = Math.max(0, Math.round((now - then) / 1000));
  if (seconds < 60) return "just now";
  if (seconds < 3600) return `${Math.floor(seconds / 60)} min ago`;
  if (seconds < 86_400) return `${Math.floor(seconds / 3600)} h ago`;
  return `${Math.floor(seconds / 86_400)} d ago`;
}

export const SHIZUKU_TEXT: Record<string, string> = { running: "Running", stopped: "Stopped", notInstalled: "Not installed" };

export function parseTags(text: string): string[] {
  return [...new Set(text.split(",").map((tag) => tag.trim()).filter(Boolean))];
}

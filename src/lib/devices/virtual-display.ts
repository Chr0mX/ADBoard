/*
 * Virtual displays: an independent Android display on a phone, made by the
 * scrcpy server on the agent. It shows up as one more device whose serial is
 * `<phone serial>#vd<N>`. These rules mirror the agent's
 * `virtual_display.rs`, which is what actually enforces them.
 */

export const MIN_SIDE = 120;
export const MAX_SIDE = 4096;
export const MIN_DPI = 72;
export const MAX_DPI = 640;

export interface VirtualDisplaySpec {
  width: number;
  height: number;
  dpi: number;
  /** `pkg`, `+pkg` (force-stop first) or `?name`. */
  startApp?: string;
  /** Keep the apps when the display closes (they move to the main display). */
  keepContent?: boolean;
}

export const SIZE_PRESETS: Array<{ id: string; label: string; width: number; height: number; dpi: number }> = [
  { id: "phone", label: "Phone, 1080 × 1920", width: 1080, height: 1920, dpi: 320 },
  { id: "landscape", label: "Landscape, 1920 × 1080", width: 1920, height: 1080, dpi: 320 },
  { id: "small", label: "Small, 720 × 1280", width: 720, height: 1280, dpi: 240 },
  { id: "tablet", label: "Tablet, 1600 × 2560", width: 1600, height: 2560, dpi: 320 },
];

export const DEFAULT_SPEC: VirtualDisplaySpec = { width: 1080, height: 1920, dpi: 320 };

const KEY = /^(.+)#vd([1-9]\d*)$/;

/** True for a virtual display's serial or id (`<serial>#vd<N>`). */
export function isVirtualKey(serial: string): boolean {
  return KEY.test(serial);
}

export function parseDisplayKey(key: string): { serial: string; index: number } | null {
  const match = KEY.exec(key);
  return match ? { serial: match[1], index: Number(match[2]) } : null;
}

export function displayKey(serial: string, index: number): string {
  return `${serial}#vd${index}`;
}

type Screen = { name: string; serial: string };

/** How many phones these are: a phone and its virtual displays are one. */
export function phoneCount(devices: readonly Screen[]): number {
  return new Set(devices.map((device) => parseDisplayKey(device.serial)?.serial ?? device.serial)).size;
}

const WHOLE_PHONE = {
  restartAdb: "drops the whole phone's ADB link",
  reboot: "restarts the whole phone",
  shutdown: "turns the whole phone off",
} as const;

/**
 * What a confirmation has to add when virtual displays are among the devices: a display has no power button or ADB link
 * of its own, so its phone does it, and a display does not survive that. Null when there are none.
 */
export function displayWarning(op: "reconnect" | keyof typeof WHOLE_PHONE, devices: readonly Screen[]): string | null {
  const displays = devices.filter((device) => isVirtualKey(device.serial));
  if (displays.length === 0) return null;
  const names = displays.map((display) => display.name).join(", ");
  const one = displays.length === 1;
  if (op === "reconnect") {
    return one ? `${names} closes and opens again, so the apps on it close.` : `${names} close and open again, so the apps on them close.`;
  }
  return one
    ? `${names} is a virtual display: this ${WHOLE_PHONE[op]}, and the display closes.`
    : `${names} are virtual displays: this ${WHOLE_PHONE[op]} for each, and the displays close.`;
}

/** `pkg`, `+pkg` or `?name`: package characters only (the agent puts it in a shell string). */
export function validStartApp(value: string): boolean {
  const body = /^[+?]/.test(value) ? value.slice(1) : value;
  return body.length > 0 && body.length <= 200 && /^[A-Za-z0-9._-]+$/.test(body);
}

/** `pkg/.Activity` or `pkg/com.x.Activity$Inner`. */
export function validComponent(value: string): boolean {
  return /^[A-Za-z0-9._]{1,200}\/[A-Za-z0-9._$]{1,200}$/.test(value);
}

/** The first problem with `spec`, in words, or null when the agent will accept it. */
export function specError(spec: VirtualDisplaySpec): string | null {
  const side = (n: number) => Number.isInteger(n) && n >= MIN_SIDE && n <= MAX_SIDE;
  if (!side(spec.width) || !side(spec.height)) {
    return `Width and height must be whole numbers from ${MIN_SIDE} to ${MAX_SIDE}.`;
  }
  if (!Number.isInteger(spec.dpi) || spec.dpi < MIN_DPI || spec.dpi > MAX_DPI) {
    return `Density must be a whole number from ${MIN_DPI} to ${MAX_DPI}.`;
  }
  const app = spec.startApp?.trim();
  if (app && !validStartApp(app)) return "The app must be a package name such as org.mozilla.firefox.";
  return null;
}

/** `pkg` alone: ADBoard finds the screen that opens it. */
export function validPackage(value: string): boolean {
  return value.includes(".") && /^[A-Za-z0-9._]{1,200}$/.test(value);
}

/** localStorage key for the size, density and app the create dialog starts from. */
export const DEFAULTS_KEY = "adboard-virtual-display-defaults";

/** The id of the preset that matches `spec`, or "custom". */
export function presetIdFor(spec: Pick<VirtualDisplaySpec, "width" | "height" | "dpi">): string {
  const match = SIZE_PRESETS.find((p) => p.width === spec.width && p.height === spec.height && p.dpi === spec.dpi);
  return match ? match.id : "custom";
}

/** The saved defaults, or the built-in ones when nothing valid is saved. */
export function parseDefaults(raw: string | null): VirtualDisplaySpec {
  if (!raw) return { ...DEFAULT_SPEC };
  try {
    const value = JSON.parse(raw) as Partial<VirtualDisplaySpec> | null;
    const candidate: VirtualDisplaySpec = {
      width: Number(value?.width),
      height: Number(value?.height),
      dpi: Number(value?.dpi),
      startApp: typeof value?.startApp === "string" ? value.startApp : "",
      ...(value?.keepContent === true ? { keepContent: true } : {}),
    };
    return specError(candidate) === null ? candidate : { ...DEFAULT_SPEC };
  } catch {
    return { ...DEFAULT_SPEC };
  }
}

export function serializeDefaults(spec: VirtualDisplaySpec): string {
  return JSON.stringify({
    width: spec.width,
    height: spec.height,
    dpi: spec.dpi,
    startApp: spec.startApp?.trim() ?? "",
    ...(spec.keepContent ? { keepContent: true } : {}),
  });
}

/*
 * Screen sizes, in one place for the three controls that set one:
 *
 * - "Phone display size & DPI" (Settings, Stream, and More tools) really changes every online phone: `wm size`, and `wm density` when the
 *   size names a density;
 * - "Set this macro's phones to …" (a macro's settings) does the same for that macro's phones only;
 * - "Size of the new display" (virtual displays) belongs to the new display and never touches the phone.
 *
 * Pure module: runs under `node --test`.
 */
import type { Device } from "@/lib/devices/types";

/** The one name of the control that changes phones, wherever it is. */
export const PHONE_DISPLAY_LABEL = "Phone display size & DPI";
/** The way back, in Settings. */
export const RESET_LABEL = "Reset to each phone's own display size";

/** "900 × 1600", "900 × 1600, 320 dpi". */
export function sizeText(width: number, height: number, dpi?: number | null): string {
  return `${width} × ${height}${dpi ? `, ${dpi} dpi` : ""}`;
}

/** A size to give phones. `arg` is the agent's `displaySize` argument. */
export interface PhoneSize {
  label: string;
  arg: string;
}

/** The `displaySize` argument that puts a phone back to its own size and density. */
export const OWN_SIZE = "reset";

export const PHONE_SIZES: ReadonlyArray<PhoneSize & { id: string }> = [
  { id: "native", label: "Each phone's own", arg: OWN_SIZE },
  { id: "900x1600", label: sizeText(900, 1600), arg: "900x1600" },
  { id: "1080x1920", label: `${sizeText(1080, 1920)} (16:9)`, arg: "1080x1920" },
  { id: "1080x2400", label: `${sizeText(1080, 2400)} (20:9)`, arg: "1080x2400" },
  // Size and density, for macros made on a 900 × 1600, 320 dpi emulator.
  { id: "900x1600@320", label: sizeText(900, 1600, 320), arg: "900x1600@320" },
];

/** Size and density of a macro's reference screen, for its phones. */
export function referenceSize(width: number, height: number, dpi: number): PhoneSize {
  return { label: sizeText(width, height, dpi), arg: `${width}x${height}@${dpi}` };
}

type Target = Pick<Device, "name" | "serial" | "status" | "platform">;

/** The online phones whose own screen can be resized, and the online ones left out with the reason. */
export function resizeTargets<T extends Target>(devices: readonly T[], mayChange: (device: T) => boolean = () => true) {
  const phones: T[] = [];
  const skipped: Array<{ name: string; why: string }> = [];
  for (const device of devices) {
    if (device.status !== "online") continue;
    // `<serial>#vd<N>` is a virtual display of a phone that is in the list itself.
    if (/#vd[1-9]\d*$/.test(device.serial)) skipped.push({ name: device.name, why: "keeps the size it was made with" });
    else if (device.platform === "ios") skipped.push({ name: device.name, why: "an iPhone's size cannot be changed" });
    else if (!mayChange(device)) skipped.push({ name: device.name, why: "needs Full Admin" });
    else phones.push(device);
  }
  return { phones, skipped };
}

/** Does every one of these phones report this size? The density is not in what a phone reports. */
export function allReport(size: PhoneSize, phones: ReadonlyArray<Pick<Device, "resolution">>): boolean {
  const [pixels] = size.arg.split("@");
  return phones.length > 0 && phones.every(({ resolution }) => pixels === `${resolution.width}x${resolution.height}`);
}

/** The phones left out, together by reason. */
export function skippedByReason(skipped: ReadonlyArray<{ name: string; why: string }>): Array<{ why: string; names: string[] }> {
  const groups = new Map<string, string[]>();
  for (const { name, why } of skipped) groups.set(why, [...(groups.get(why) ?? []), name]);
  return [...groups].map(([why, names]) => ({ why, names }));
}

export type ResizeScope = "all" | "macro";

const LEFT_OUT_SHOWN = 4;

/** What the confirmation says. The same words for both controls, so what changes is never a guess. */
export function resizeCopy(
  scope: ResizeScope,
  size: PhoneSize,
  phones: ReadonlyArray<{ name: string }>,
  skipped: ReadonlyArray<{ name: string; why: string }>,
): { title: string; lines: string[] } {
  const back = size.arg === OWN_SIZE;
  const names = phones.map((phone) => phone.name).join(", ");
  const which =
    phones.length === 1 ? names : scope === "all" ? `all ${phones.length} online phones` : `this macro's ${phones.length} phones`;
  const lines = [
    back ? `${names}: back to ${phones.length === 1 ? "its" : "each phone's"} own size.` : `${names}: set to ${size.label}.`,
    scope === "all"
      ? "This is every online phone, not only the ones you are controlling. It changes the phones themselves, and their streams restart."
      : "Only the phones ticked for this macro. It changes the phones themselves, and their streams restart.",
  ];
  if (!back) lines.push(`To undo it, use “${RESET_LABEL}” under ${PHONE_DISPLAY_LABEL} (Settings, Stream).`);
  if (skipped.length > 0) {
    const shown = skipped.slice(0, LEFT_OUT_SHOWN).map((device) => `${device.name} (${device.why})`);
    const more = skipped.length - shown.length;
    lines.push(`Not changed: ${shown.join(", ")}${more > 0 ? ` and ${more} more` : ""}.`);
  }
  return { title: back ? `Put ${which} back to ${phones.length === 1 ? "its" : "their"} own screen size?` : `Change the screen size of ${which}?`, lines };
}

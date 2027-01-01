/*
 * What each kind of phone can do, decided once. An iPhone has no adb and no scrcpy, so everything built on those is for
 * Android phones only; the agent refuses it too. Pure: runs under `node --test`.
 */
import type { Device } from "@/lib/devices/types";
import { isVirtualKey } from "@/lib/devices/virtual-display";

type Phone = Pick<Device, "platform">;

/** What a person can do to a whole phone from its controls. */
export type PhoneAction = "reconnect" | "rotate" | "restartAdb" | "reboot" | "shutdown";

/** `SessionStatus.backend` of an iPhone on iOS 26 or older, which WebDriverAgent drives. */
const OLDER_IPHONE = "ios-mjpeg";

export function isIphone(phone: Phone | null | undefined): boolean {
  return phone?.platform === "ios";
}

/** The phones that have apps, files, a shell and stream options here. */
export function androidPhones<T extends Phone>(phones: readonly T[]): T[] {
  return phones.filter((phone) => !isIphone(phone));
}

/** The phones whose own screen can be kept upright: no iPhones, and no virtual displays, which are not a phone's screen. */
export function portraitPhones<T extends Pick<Device, "platform" | "serial">>(phones: readonly T[]): T[] {
  return androidPhones(phones).filter((phone) => !isVirtualKey(phone.serial));
}

/** An iPhone that WebDriverAgent drives: it cannot be turned, muted or woken from here. */
export function isOlderIphone(phone: Phone | null | undefined, backend: string | null | undefined): boolean {
  return isIphone(phone) && backend === OLDER_IPHONE;
}

/** Whether the phone can do it. `backend`: what the agent says drives it. */
export function canDo(action: PhoneAction, phone: Phone | null | undefined, backend?: string | null): boolean {
  if (!isIphone(phone) || action === "reconnect") return true;
  return action === "rotate" && !isOlderIphone(phone, backend);
}

/** For a question about several phones: the ones the action leaves out, or null. */
export function leftOutLine(phones: ReadonlyArray<{ name: string }>): string | null {
  if (phones.length === 0) return null;
  return `Not on ${phones.map((phone) => phone.name).join(", ")}: an iPhone cannot do this.`;
}

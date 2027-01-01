/*
 * Force portrait: reading what the agent's `forcePortrait` operation answers, and saying it. Pure: no React, no requests.
 */
import { canAdminister } from "@/lib/access/access-core";
import { isIphone, portraitPhones } from "@/lib/devices/phone-kind";
import type { Device } from "@/lib/devices/types";
import { isVirtualKey } from "@/lib/devices/virtual-display";
import { failureText, type OpResult } from "@/lib/ui/op-results";

/** `lock`: auto-rotate off and upright. `strict`: also over what apps ask for. */
export type PortraitMode = "off" | "lock" | "strict";

export interface PhonePortrait {
  mode: PortraitMode;
  strictSupported: boolean;
  /** What the phone did differently from what was asked, or "". */
  note: string;
}

export const PORTRAIT_HINT =
  "Standard locks auto-rotate upright. Strict also forces landscape-only apps upright on supported Android versions.";
export const ROTATE_HINT = "Force portrait is on. Rotate turns the phone out of it until you switch Force portrait on again.";

/** The agent's answer: `on` or `off`, then `name: value` lines. Null when it is something else. */
export function parsePortrait(output: string | null | undefined): PhonePortrait | null {
  const [first, ...rest] = (output ?? "").trim().split("\n").map((line) => line.trim());
  if (first !== "on" && first !== "off") return null;
  const value = (name: string) => rest.find((line) => line.startsWith(`${name}: `))?.slice(name.length + 2) ?? "";
  return { mode: first === "off" ? "off" : value("mode") === "strict" ? "strict" : "lock", strictSupported: value("strict") !== "unsupported", note: value("note") };
}

/** What to tell the person after a change: every refusal and every phone that did something else, by name. */
export function portraitNote(wanted: PortraitMode, results: readonly OpResult[]): string {
  const said: string[] = [];
  const failed = failureText(results);
  if (failed) said.push(`Force portrait did not change on ${failed}`);
  const done = results.filter((result) => result.ok);
  const notes = done.map((result) => ({ name: result.deviceName || "Phone", note: parsePortrait(result.output)?.note ?? "" })).filter(({ note }) => note);
  for (const { name, note } of notes) said.push(`${name}: ${note}`);
  if (done.length > 0 && notes.length === 0) {
    const where = failed ? " for the others" : "";
    said.push(wanted === "off" ? `Force portrait is off${where}` : `Force portrait is on${where}: ${wanted === "strict" ? "strict" : "standard lock"}`);
  }
  return said.join(" · ");
}

export interface PortraitSummary {
  /** On for every phone that answered. */
  on: boolean;
  strict: boolean;
  /** At least one of them can do Strict, or has not said yet. */
  strictSupported: boolean;
  /** "On for 1 of 3 phones" when they differ, else "". */
  mixed: string;
}

/** One switch for several phones. Phones that have not answered are left out. */
export function summarizePortrait(states: ReadonlyArray<PhonePortrait | undefined>): PortraitSummary {
  const known = states.filter((state) => state !== undefined);
  const forced = known.filter((state) => state.mode !== "off");
  const strict = known.filter((state) => state.mode === "strict");
  const on = known.length > 0 && forced.length === known.length;
  let mixed = "";
  if (forced.length > 0 && !on) mixed = `On for ${forced.length} of ${known.length} phones`;
  else if (on && strict.length > 0 && strict.length < known.length) mixed = `Strict on ${strict.length} of ${known.length} phones`;
  return { on, strict: on && strict.length === known.length, strictSupported: known.length === 0 || known.some((state) => state.strictSupported), mixed };
}

/** The phones a change would reach, and a line saying what is left out, or null. */
export function portraitTargets(chosen: readonly Device[]): { phones: Device[]; leftOut: string | null } {
  const physical = portraitPhones(chosen);
  const online = physical.filter((phone) => phone.status === "online");
  const phones = online.filter(canAdminister);
  const count = (n: number, one: string, many: string) => (n === 0 ? [] : [`${n} ${n === 1 ? one : many}`]);
  const parts = [
    ...count(chosen.filter(isIphone).length, "iPhone", "iPhones"),
    ...count(chosen.filter((phone) => !isIphone(phone) && isVirtualKey(phone.serial)).length, "virtual display", "virtual displays"),
    ...count(physical.length - online.length, "offline phone", "offline phones"),
    ...count(online.length - phones.length, "phone you are not Full Admin of", "phones you are not Full Admin of"),
  ];
  return { phones, leftOut: parts.length > 0 ? `Skipped: ${parts.join(", ")}.` : null };
}

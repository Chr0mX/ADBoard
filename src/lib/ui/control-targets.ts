/**
 * A page such as Apps or Files starts with the phones Control drives, and then has its own ticks. This says whether the
 * two are still the same, so a page never acts on other phones than the person thinks. Pure: runs under `node --test`.
 */

export interface TargetPhone {
  id: string;
  name: string;
  status: string;
}

export type TargetComparison =
  /** Control drives no phone this page can use: there is nothing to compare with. */
  | { state: "none" }
  | { state: "same" }
  /** `control`: the names to offer, shortened. */
  | { state: "differs"; control: string };

const NAMES_SHOWN = 3;

/** "S24, S9 and 2 more" */
export function shortNames(phones: ReadonlyArray<{ name: string }>, shown = NAMES_SHOWN): string {
  const names = phones.slice(0, shown).map((phone) => phone.name);
  const more = phones.length - names.length;
  return more > 0 ? `${names.join(", ")} and ${more} more` : names.join(", ");
}

/**
 * `phones`: every phone the page lists. `ticked`: its own choice. `control`: what Control drives now (online phones).
 * An offline ticked phone does not make a difference: Control leaves offline phones out by itself.
 */
export function compareTargets(
  phones: readonly TargetPhone[],
  ticked: ReadonlySet<string>,
  control: ReadonlyArray<{ id: string }>,
): TargetComparison {
  const controlIds = new Set(control.map((phone) => phone.id));
  const online = phones.filter((phone) => phone.status === "online");
  const driven = online.filter((phone) => controlIds.has(phone.id));
  if (driven.length === 0) return { state: "none" };
  const same = online.every((phone) => ticked.has(phone.id) === controlIds.has(phone.id));
  return same ? { state: "same" } : { state: "differs", control: shortNames(driven) };
}

/**
 * The phones a page starts with: the one it was opened for (from that phone's own menu), else the ones Control drives,
 * else `fallback`.
 */
export function startingTargets<T extends { id: string }>(
  phones: readonly T[],
  openedFor: string | null,
  control: readonly T[],
  fallback: readonly T[] = phones.slice(0, 1),
): string[] {
  const one = openedFor === null ? undefined : phones.find((phone) => phone.id === openedFor);
  if (one) return [one.id];
  const known = new Set(phones.map((phone) => phone.id));
  const driven = control.filter((phone) => known.has(phone.id));
  return (driven.length > 0 ? driven : fallback).map((phone) => phone.id);
}

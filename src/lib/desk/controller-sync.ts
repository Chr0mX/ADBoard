/** Comparing two controllers' libraries, without React or the network. Runs under `node --test`. */

export type SyncKind = "macro" | "script" | "app" | "group";
export type SyncState = "same" | "onlyHere" | "onlyThere" | "newerHere" | "newerThere" | "different";
/** `pull`: from the other controller to this one. */
export type SyncDirection = "pull" | "push";

export interface SyncCopy {
  digest: string;
  updatedAt?: number;
  size?: number;
}

export interface SyncItem {
  kind: SyncKind;
  id: string;
  name: string;
  nameThere?: string;
  state: SyncState;
  here?: SyncCopy;
  there?: SyncCopy;
}

export interface SyncChoice {
  kind: SyncKind;
  id: string;
  here?: string;
  there?: string;
  overwrite: boolean;
}

export interface SyncOutcome {
  kind: SyncKind;
  id: string;
  name: string;
  replaced?: boolean;
  why?: string;
}

export const KIND_LABEL: Record<SyncKind, string> = { macro: "Macros", script: "Shell Automation scripts", app: "Apps", group: "Phone groups for scripts" };
export const syncKey = (item: { kind: SyncKind; id: string }) => `${item.kind}:${item.id}`;

/** Is there anything to move this way? */
export function canMove(item: SyncItem, direction: SyncDirection): boolean {
  return item.state !== "same" && Boolean(direction === "pull" ? item.there : item.here);
}

/** Moving it would replace a newer copy, or one nothing is known about: only when somebody ticks it. */
export function replacesNewer(item: SyncItem, direction: SyncDirection): boolean {
  return item.state === "different" || item.state === (direction === "pull" ? "newerHere" : "newerThere");
}

/** Ticked at first: what is new, or newer where it comes from. */
export function safePicks(items: SyncItem[], direction: SyncDirection): Set<string> {
  return new Set(items.filter((i) => canMove(i, direction) && !replacesNewer(i, direction)).map(syncKey));
}

/** What moving it does, in words. `other` is the other controller's name. */
export function moveText(item: SyncItem, direction: SyncDirection, other: string): string {
  const at = direction === "pull" ? "here" : `on ${other}`;
  if (item.state === "onlyHere" || item.state === "onlyThere") return `New ${at}`;
  if (item.state === "different") return `Differs, and has no date. Replaces the one ${at}`;
  return replacesNewer(item, direction) ? `Older than the one ${at}, and would replace it` : `Newer than the one ${at}`;
}

/** The choices to send: with the digests of the list, so a change since then is noticed. */
export function choices(items: SyncItem[], picked: Set<string>, direction: SyncDirection): SyncChoice[] {
  return items
    .filter((i) => picked.has(syncKey(i)) && canMove(i, direction))
    .map((i) => ({ kind: i.kind, id: i.id, ...(i.here ? { here: i.here.digest } : {}), ...(i.there ? { there: i.there.digest } : {}), overwrite: replacesNewer(i, direction) }));
}

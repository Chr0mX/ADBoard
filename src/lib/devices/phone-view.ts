/*
 * How a list of phones is searched, narrowed, sorted and grouped. Pure functions (no React, no browser APIs), so they
 * run under `node --test`. They only decide what is shown: which phones are controlled is decided elsewhere
 * (`lib/ui/control-targets.ts`) and does not change with them.
 */
import type { Device, DeviceStatus, Platform } from "./types";

/** A phone in no group. The same value as `NO_GROUP` in access-core.ts. */
export const WITHOUT_GROUP = "none";

export const SORTS = {
  listed: "As listed",
  name: "Name",
  status: "Status",
  model: "Model",
  battery: "Battery, lowest first",
} as const;
export type SortBy = keyof typeof SORTS;

export const GROUPINGS = {
  auto: "Automatic",
  none: "Not grouped",
  host: "Computer",
  status: "Status",
  group: "Group",
  platform: "Android or iPhone",
} as const;
export type GroupBy = keyof typeof GROUPINGS;

export type ScreenKind = "phone" | "display";

/** What is chosen. An empty string means "any". */
export interface PhoneView {
  status: DeviceStatus | "";
  platform: Platform | "";
  kind: ScreenKind | "";
  /** A group's id, or `WITHOUT_GROUP`. */
  group: string;
  tag: string;
  host: string;
  sort: SortBy;
  groupBy: GroupBy;
}

export const DEFAULT_VIEW: PhoneView = { status: "", platform: "", kind: "", group: "", tag: "", host: "", sort: "listed", groupBy: "auto" };
const FILTERS = ["status", "platform", "kind", "group", "tag", "host"] as const;

export const STATUS_NAMES: Record<DeviceStatus, string> = {
  online: "Online",
  offline: "Offline",
  unauthorized: "Unauthorized",
  stale: "Unreachable",
};
const STATUS_ORDER: readonly DeviceStatus[] = ["online", "unauthorized", "stale", "offline"];

/** Tags from elsewhere (the ones Automation keeps), by phone id. */
export type MoreTags = Readonly<Record<string, readonly string[]>>;

export const kindOf = (phone: Pick<Device, "serial">): ScreenKind => (/#vd[1-9]\d*$/.test(phone.serial) ? "display" : "phone");
const platformOf = (phone: Device): Platform => phone.platform ?? "android";
export const hostKeyOf = (phone: Device): string => phone.hostId || phone.host || "local";
export const hostNameOf = (phone: Device): string => phone.host || phone.hostId || "local";

const tagKey = (tag: string) => tag.trim().toLowerCase();
function tagsOf(phone: Device, more: MoreTags): string[] {
  return [...(phone.tags ?? []), ...(more[phone.id] ?? [])].filter((tag) => tag.trim());
}

const byText = (a: string, b: string) => a.localeCompare(b, undefined, { sensitivity: "base", numeric: true });

/** The saved view. Anything unknown or damaged counts as "any". */
export function parseView(raw: string | null): PhoneView {
  try {
    const saved = JSON.parse(raw ?? "") as Partial<Record<keyof PhoneView, unknown>> | null;
    if (!saved || typeof saved !== "object") return DEFAULT_VIEW;
    const text = (key: keyof PhoneView) => (typeof saved[key] === "string" ? (saved[key] as string).slice(0, 200) : "");
    const oneOf = <T extends string>(key: keyof PhoneView, values: readonly T[], fallback: T | ""): T | "" => values.find((v) => v === text(key)) ?? fallback;
    return {
      status: oneOf("status", STATUS_ORDER, ""),
      platform: oneOf("platform", ["android", "ios"], ""),
      kind: oneOf("kind", ["phone", "display"], ""),
      group: text("group"),
      tag: text("tag"),
      host: text("host"),
      sort: oneOf("sort", Object.keys(SORTS) as SortBy[], "listed") || "listed",
      groupBy: oneOf("groupBy", Object.keys(GROUPINGS) as GroupBy[], "auto") || "auto",
    };
  } catch {
    return DEFAULT_VIEW;
  }
}

/** What to save: only what differs from the start. Null when nothing does. */
export function serializeView(view: PhoneView): string | null {
  const changed = Object.entries(view).filter(([key, value]) => value !== DEFAULT_VIEW[key as keyof PhoneView]);
  return changed.length === 0 ? null : JSON.stringify(Object.fromEntries(changed));
}

export interface Choice {
  id: string;
  name: string;
}

/** What there is to choose from. A list with fewer than two entries is not worth a question. */
export interface ViewChoices {
  statuses: Choice[];
  platforms: Choice[];
  kinds: Choice[];
  groups: Choice[];
  tags: Choice[];
  hosts: Choice[];
}

export function viewChoices(phones: readonly Device[], more: MoreTags = {}): ViewChoices {
  const named = (entries: Iterable<[string, string]>) => [...new Map(entries)].map(([id, name]) => ({ id, name })).sort((a, b) => byText(a.name, b.name));
  const present = <T extends string>(all: readonly T[], has: (value: T) => boolean, name: (value: T) => string) =>
    all.filter(has).map((id) => ({ id, name: name(id) }));
  const statuses = new Set(phones.map((phone) => phone.status));
  const platforms = new Set(phones.map(platformOf));
  const kinds = new Set(phones.map(kindOf));
  const tags = new Map<string, string>();
  for (const phone of phones) for (const tag of tagsOf(phone, more)) if (!tags.has(tagKey(tag))) tags.set(tagKey(tag), tag.trim());
  return {
    statuses: present(STATUS_ORDER, (s) => statuses.has(s), (s) => STATUS_NAMES[s]),
    platforms: present(["android", "ios"] as const, (p) => platforms.has(p), (p) => (p === "ios" ? "iPhone" : "Android")),
    kinds: present(["phone", "display"] as const, (k) => kinds.has(k), (k) => (k === "display" ? "Virtual displays" : "Phones")),
    groups: named(phones.flatMap((phone) => (phone.groups ?? []).map((group): [string, string] => [group.id, group.name]))),
    tags: named(tags),
    hosts: named(phones.map((phone): [string, string] => [hostKeyOf(phone), hostNameOf(phone)])),
  };
}

/**
 * The view as it can be applied now. A saved group, tag or computer that no phone has any more is left out: it would
 * hide every phone, with nothing on the page to say why.
 */
export function usableView(view: PhoneView, choices: ViewChoices): PhoneView {
  const known = (id: string, list: readonly Choice[]) => (list.some((choice) => choice.id === id) ? id : "");
  return {
    ...view,
    // No such phones right now, but there may be in a moment: a status is kept as chosen.
    platform: choices.platforms.length > 1 ? view.platform : "",
    kind: choices.kinds.length > 1 ? view.kind : "",
    group: view.group === WITHOUT_GROUP && choices.groups.length > 0 ? view.group : known(view.group, choices.groups),
    tag: known(view.tag, choices.tags),
    host: choices.hosts.length > 1 ? known(view.host, choices.hosts) : "",
  };
}

/** How many filters narrow the list (sorting and grouping hide nothing). */
export function filterCount(view: PhoneView): number {
  return FILTERS.filter((key) => view[key] !== "").length;
}

/** The same view with every filter off; the order stays. */
export function withoutFilters(view: PhoneView): PhoneView {
  return { ...DEFAULT_VIEW, sort: view.sort, groupBy: view.groupBy };
}

/** Every word typed must be somewhere: name, model, serial (the address of a Wi-Fi phone), computer, group, tag, note. */
export function matchesPhoneSearch(phone: Device, search: string, more: MoreTags = {}): boolean {
  const words = search.toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return true;
  const text = [
    phone.name,
    phone.model,
    phone.modelName ?? "",
    phone.serial,
    hostNameOf(phone),
    phone.notes ?? "",
    ...(phone.groups ?? []).map((group) => group.name),
    ...tagsOf(phone, more),
  ]
    .join("\n")
    .toLowerCase();
  return words.every((word) => text.includes(word));
}

function passes(phone: Device, view: PhoneView, more: MoreTags): boolean {
  if (view.status && phone.status !== view.status) return false;
  if (view.platform && platformOf(phone) !== view.platform) return false;
  if (view.kind && kindOf(phone) !== view.kind) return false;
  if (view.host && hostKeyOf(phone) !== view.host) return false;
  if (view.tag && !tagsOf(phone, more).some((tag) => tagKey(tag) === view.tag)) return false;
  const groups = phone.groups ?? [];
  if (view.group === WITHOUT_GROUP) return groups.length === 0;
  return !view.group || groups.some((group) => group.id === view.group);
}

function compare(sort: SortBy, a: Device, b: Device): number {
  switch (sort) {
    case "listed":
      return 0;
    case "name":
      return byText(a.name, b.name);
    case "status":
      return STATUS_ORDER.indexOf(a.status) - STATUS_ORDER.indexOf(b.status) || byText(a.name, b.name);
    case "model":
      return byText(a.modelName || a.model, b.modelName || b.model) || byText(a.name, b.name);
    case "battery":
      // Unknown last: an offline phone's battery says nothing.
      return (a.battery ?? 101) - (b.battery ?? 101) || byText(a.name, b.name);
  }
}

/** The phones to show, in order. The same array when nothing is chosen, so memoised lists stay as they are. */
export function shownPhones(phones: Device[], view: PhoneView, search = "", more: MoreTags = {}): Device[] {
  const narrowed = search.trim() || filterCount(view) > 0;
  const kept = narrowed ? phones.filter((phone) => passes(phone, view, more) && matchesPhoneSearch(phone, search, more)) : phones;
  return view.sort === "listed" ? kept : [...kept].sort((a, b) => compare(view.sort, a, b));
}

export interface PhoneSection {
  key: string;
  label: string;
  phones: Device[];
}

/**
 * The list under headings. "Automatic" is one heading per computer, when there is more than one. A phone in several
 * groups is listed once, under the first of them by name (the group filter finds it under every one).
 */
export function phoneSections(phones: Device[], groupBy: GroupBy): PhoneSection[] {
  if (groupBy === "none" || phones.length === 0) return phones.length === 0 ? [] : [{ key: "all", label: "", phones }];
  const sections = new Map<string, PhoneSection & { rank: number }>();
  const put = (phone: Device, key: string, label: string, rank = 0) => {
    const section = sections.get(key);
    if (section) section.phones.push(phone);
    else sections.set(key, { key, label, phones: [phone], rank });
  };
  for (const phone of phones) {
    switch (groupBy) {
      case "status":
        put(phone, phone.status, STATUS_NAMES[phone.status], STATUS_ORDER.indexOf(phone.status));
        break;
      case "platform":
        put(phone, platformOf(phone), platformOf(phone) === "ios" ? "iPhone" : "Android");
        break;
      case "group": {
        const first = [...(phone.groups ?? [])].sort((a, b) => byText(a.name, b.name))[0];
        if (first) put(phone, first.id, first.name);
        else put(phone, WITHOUT_GROUP, "No group", 1);
        break;
      }
      default:
        put(phone, hostKeyOf(phone), hostNameOf(phone));
    }
  }
  const list = [...sections.values()].sort((a, b) => a.rank - b.rank || byText(a.label, b.label)).map(({ key, label, phones }) => ({ key, label, phones }));
  // One computer needs no heading; asked for by name, it gets one.
  return groupBy === "auto" && list.length === 1 ? [{ key: "all", label: "", phones }] : list;
}

/** The order for a page of tiles, which has no headings: phones of one section stay together when a grouping was chosen. */
export function tileOrder(phones: Device[], groupBy: GroupBy): Device[] {
  return groupBy === "auto" || groupBy === "none" ? phones : phoneSections(phones, groupBy).flatMap((section) => section.phones);
}

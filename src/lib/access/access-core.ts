/**
 * Who may do what, without React: the four access levels, what each allows on a phone, how the agent explains where a
 * level comes from, and the small rules the Users and Groups pages share. The agent enforces every rule here; these
 * helpers only decide what the page shows, so a mistake can hide or disable a control but never grant anything.
 */

export type Level = "none" | "view" | "control" | "admin";
export type Role = "global_admin" | "standard";
export type UserStatus = "active" | "disabled";

export const LEVELS: readonly Level[] = ["none", "view", "control", "admin"];

export const LEVEL_LABEL: Record<Level, string> = {
  none: "No Access",
  view: "View Only",
  control: "Control",
  admin: "Full Admin",
};

/** One line under each level: what it lets a person do. */
export const LEVEL_HELP: Record<Level, string> = {
  none: "The phone is hidden: not listed, not searchable, not reachable.",
  view: "See the phone's status and details and watch its screen. No touch, typing or settings.",
  control: "Everything View Only allows, plus touch, typing, navigation, apps, screenshots and recordings.",
  admin: "Everything Control allows, plus the phone's settings, name, groups, installs, files, shell and who has access.",
};

export const ROLE_LABEL: Record<Role, string> = { global_admin: "Global Admin", standard: "Standard" };

export interface GroupRef {
  id: string;
  name: string;
  color: string;
}

/** Where a level comes from, as the agent reports it. */
export type AccessSource = { kind: "global" } | { kind: "phone" } | { kind: "groups"; groups: GroupRef[] } | { kind: "default" };

export interface Effective {
  level: Level;
  source: AccessSource;
}

/** The access-related fields the agent adds to a phone. Absent on older agents and with no accounts (everything allowed). */
export interface PhoneAccess {
  groups?: GroupRef[];
  access?: Effective;
  notes?: string;
  tags?: string[];
}

export function levelRank(level: Level): number {
  return LEVELS.indexOf(level);
}

export function atLeast(level: Level, need: Level): boolean {
  return levelRank(level) >= levelRank(need);
}

/** The level to act on: a phone with no `access` field comes from an agent that does not restrict anything. */
export function levelOf(phone: PhoneAccess | null | undefined): Level {
  return phone?.access?.level ?? "admin";
}

export const canView = (phone: PhoneAccess | null | undefined): boolean => atLeast(levelOf(phone), "view");
export const canControl = (phone: PhoneAccess | null | undefined): boolean => atLeast(levelOf(phone), "control");
export const canAdminister = (phone: PhoneAccess | null | undefined): boolean => atLeast(levelOf(phone), "admin");
/** Watching but not operating: the phone screen shows the read-only indicator. */
export const isViewOnly = (phone: PhoneAccess | null | undefined): boolean => levelOf(phone) === "view";

export function groupsOf(phone: PhoneAccess | null | undefined): GroupRef[] {
  return phone?.groups ?? [];
}

/** "Set on this phone", "From group Lab", "From groups Lab and Office (the highest wins)" … */
export function sourceText(source: AccessSource | undefined): string {
  if (!source) return "";
  switch (source.kind) {
    case "global":
      return "Global Admin: full access to everything";
    case "phone":
      return "Set on this phone";
    case "default":
      return "Nothing grants access";
    case "groups": {
      const names = source.groups.map((group) => group.name);
      if (names.length === 0) return "From a group";
      if (names.length === 1) return `From group ${names[0]}`;
      return `From groups ${names.slice(0, -1).join(", ")} and ${names[names.length - 1]} (the highest wins)`;
    }
  }
}

/** Black or white text, whichever reads on a `#rrggbb` badge. */
export function readableOn(color: string): "#000000" | "#ffffff" {
  const match = /^#([0-9a-f]{6})$/i.exec(color.trim());
  if (!match) return "#ffffff";
  const value = parseInt(match[1], 16);
  const channel = (shift: number) => {
    const c = ((value >> shift) & 255) / 255;
    return c <= 0.03928 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4);
  };
  const luminance = 0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0);
  return luminance > 0.38 ? "#000000" : "#ffffff";
}

/** The colours offered when a group is made or recoloured. */
export const GROUP_COLORS = ["#4aa3ff", "#35c28a", "#ff9f43", "#ff6b6b", "#b085f5", "#f2c94c", "#2dd4bf", "#94a3b8"] as const;

/** What a screen reader says for each of them. */
export const GROUP_COLOR_NAMES: Record<(typeof GROUP_COLORS)[number], string> = {
  "#4aa3ff": "Blue",
  "#35c28a": "Green",
  "#ff9f43": "Orange",
  "#ff6b6b": "Red",
  "#b085f5": "Purple",
  "#f2c94c": "Yellow",
  "#2dd4bf": "Teal",
  "#94a3b8": "Grey",
};

export function isHexColor(value: string): boolean {
  return /^#[0-9a-f]{6}$/i.test(value.trim());
}

/** The group filter on a phone list: `""` is every phone, `"none"` the phones in no group. */
export const NO_GROUP = "none";

export function matchesGroup(phone: PhoneAccess, filter: string): boolean {
  if (!filter) return true;
  const groups = groupsOf(phone);
  if (filter === NO_GROUP) return groups.length === 0;
  return groups.some((group) => group.id === filter);
}

/** Every group that appears on the given phones, by name (the filter's choices). */
export function groupChoices(phones: readonly PhoneAccess[]): GroupRef[] {
  const seen = new Map<string, GroupRef>();
  for (const phone of phones) for (const group of groupsOf(phone)) if (!seen.has(group.id)) seen.set(group.id, group);
  return [...seen.values()].sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" }));
}

/** What the signed-in person may open. Mirrors `capabilities` in /api/session; all false when it is missing. */
export interface Capabilities {
  manageUsers: boolean;
  viewAuditLog: boolean;
  manageSettings: boolean;
  manageGroups: boolean;
  administersPhones: boolean;
}

/** An agent with no accounts (or an older agent) restricts nothing, so everything shows as before. */
export const OPEN_CAPABILITIES: Capabilities = {
  manageUsers: true,
  viewAuditLog: true,
  manageSettings: true,
  manageGroups: true,
  administersPhones: true,
};

export const NO_CAPABILITIES: Capabilities = {
  manageUsers: false,
  viewAuditLog: false,
  manageSettings: false,
  manageGroups: false,
  administersPhones: false,
};

/** Whether the signed-in person gets a page of the desktop app. Global Admins (and open installs) see them all. */
export function sectionAllowed(section: string, isGlobalAdmin: boolean, capabilities: Capabilities): boolean {
  if (isGlobalAdmin) return true;
  switch (section) {
    case "control":
    case "macros":
      return true;
    case "users":
      return capabilities.manageUsers;
    case "groups":
      return capabilities.manageGroups || capabilities.administersPhones;
    case "manage":
    case "apps":
      // Power, installs and uninstalls are a phone's Full Admin's (the page then lists only those phones).
      return capabilities.administersPhones;
    default:
      // Files, Shell Automation, Developer, Hosts, Events, Storage and Settings hold server-wide tools.
      return false;
  }
}

// ---- accounts ----

export const MIN_PASSWORD = 8;

export interface LastLogin {
  ts: string;
  ip: string;
}

export interface UserRow {
  id: string;
  username: string;
  displayName: string;
  notes: string;
  role: Role;
  status: UserStatus;
  mustChangePassword: boolean;
  created: string;
  lastLogin: LastLogin | null;
  passkeys: number;
  /** Two-step sign-in is on. Absent from older agents. */
  twoStep?: boolean;
  sessions: number;
  hasPassword: boolean;
  setupPending: boolean;
  /** Only in the answer to creating a user or issuing a link, and only once. */
  setupToken?: string;
  /** How long that link works, in hours. */
  setupHours?: number;
}

/** The name shown for a person: their display name, else the username. */
export function personLabel(user: { username: string; displayName?: string }): string {
  return user.displayName?.trim() ? user.displayName.trim() : user.username;
}

export function isActiveGlobalAdmin(user: Pick<UserRow, "role" | "status">): boolean {
  return user.role === "global_admin" && user.status === "active";
}

/**
 * Why a change would leave ADBoard with no active Global Admin, or `null` when it would not. The agent refuses the same
 * changes; this only lets the page say so before the request.
 */
export function lockoutReason(
  users: readonly UserRow[],
  userId: string,
  change: "delete" | "disable" | "demote",
): string | null {
  const target = users.find((user) => user.id === userId);
  if (!target || !isActiveGlobalAdmin(target)) return null;
  const others = users.filter((user) => user.id !== userId && isActiveGlobalAdmin(user)).length;
  if (others > 0) return null;
  const what = change === "delete" ? "deleted" : change === "disable" ? "disabled" : "made a Standard User";
  return `This is the last active Global Admin, so it cannot be ${what}. Make someone else a Global Admin first.`;
}

/** The address a person opens to choose their own password. */
export function setupLinkUrl(origin: string, token: string): string {
  return `${origin.replace(/\/$/, "")}/login/?setup=${encodeURIComponent(token)}`;
}

/** The setup token in the address of the sign-in page, if there is one. */
export function setupTokenFrom(search: string): string | null {
  const token = new URLSearchParams(search).get("setup");
  return token && token.trim() ? token.trim() : null;
}

export function passwordProblem(password: string, confirm: string): string | null {
  if (password.length < MIN_PASSWORD) return `Use at least ${MIN_PASSWORD} characters.`;
  if (password !== confirm) return "The passwords do not match.";
  return null;
}

/** "3 min ago", "yesterday"… for the last-login column; the exact time goes in the tooltip. */
export function ago(text: string | null | undefined, now: number = Date.now()): string {
  if (!text) return "never";
  const time = new Date(text).getTime();
  if (Number.isNaN(time)) return text;
  const seconds = Math.max(0, Math.round((now - time) / 1000));
  if (seconds < 45) return "just now";
  const minutes = Math.round(seconds / 60);
  if (minutes < 60) return `${minutes} min ago`;
  const hours = Math.round(minutes / 60);
  if (hours < 24) return `${hours} h ago`;
  const days = Math.round(hours / 24);
  if (days === 1) return "yesterday";
  if (days < 45) return `${days} days ago`;
  return new Date(time).toLocaleDateString(undefined, { dateStyle: "medium" });
}

/** The levels a person may hand out: nobody can give more than the Full Admin they are. */
export function grantableLevels(): readonly Level[] {
  return LEVELS;
}

/** A user's table sorted for reading: Global Admins first, then by name. */
export function sortUsers(users: readonly UserRow[]): UserRow[] {
  return [...users].sort((a, b) => {
    if (a.role !== b.role) return a.role === "global_admin" ? -1 : 1;
    return personLabel(a).localeCompare(personLabel(b), undefined, { sensitivity: "base" });
  });
}

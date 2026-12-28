/** The full backup file (library and settings of one ADBoard). Pure module: runs under `node --test`. */

/** As in `adboard-files.ts`; a test compares them. */
export const LIBRARY_FORMAT = "adboard-library";
export const INSTANCE_FORMAT = "adboard-instance";
export const INSTANCE_VERSION = 1;
/** Typed before a restore replaces everything. */
export const REPLACE_PHRASE = "REPLACE";

export const instanceFileName = (now = new Date()) => `adboard-backup-${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, "0")}-${String(now.getDate()).padStart(2, "0")}.json`;

/** What a full backup has in it, as the dialogs list it. */
export const INCLUDED = [
  "Macros and flows with their pictures, the queue, schedules, and which macro each phone plays",
  "Shell Automation: scripts, apps, variables, phone groups and profiles",
  "Phone names, notes, tags and groups",
  "Settings shared by every browser: theme, keyboard, stream quality, taskbar, grid",
  "Saved Wi-Fi phones, and how many virtual displays a phone may have and which open again",
  "When notifications are sent, quiet hours, phone health limits, how long events are kept",
  "Automatic actions",
] as const;

/** And what never is. */
export const EXCLUDED = [
  "Accounts, passwords, passkeys, two-step secrets and signed-in browsers",
  "Who may see or control which phone",
  "Where notifications go: Discord and webhook addresses, ntfy topics, Telegram bots, browsers",
  "Saved controllers and their tokens, and the MCP server's token",
  "Web addresses of schedules: make new ones after restoring",
  "Commands typed in Developer, event history, logs and Files",
] as const;

const isObject = (value: unknown): value is Record<string, unknown> => typeof value === "object" && value !== null && !Array.isArray(value);

export interface InstanceFile {
  exportedAt: string;
  /** The text of an adboard-library.json, or null when the file has none. */
  library: string | null;
  /** For the agent to check and restore. */
  settings: Record<string, unknown> | null;
}

/** `library` is the text of an adboard-library.json; `settings` what `GET /api/system/instance` said. */
export function buildInstanceFile(library: string, settings: unknown, now = new Date()): string {
  return `${JSON.stringify({ format: INSTANCE_FORMAT, version: INSTANCE_VERSION, app: "ADBoard", exportedAt: now.toISOString(), library: JSON.parse(library) as unknown, settings }, null, 2)}\n`;
}

/** Read a full backup, or say what the file is instead. Its parts are checked where they are used. */
export function readInstanceFile(text: string): InstanceFile {
  let parsed: unknown;
  try {
    parsed = JSON.parse(text.replace(/^\uFEFF/, ""));
  } catch {
    throw new Error("That file is not JSON");
  }
  if (isObject(parsed) && parsed.format === LIBRARY_FORMAT) throw new Error("That is a library file: restore it with Import library.");
  if (!isObject(parsed) || parsed.format !== INSTANCE_FORMAT) throw new Error("That is not a full backup of ADBoard.");
  const version = Number(parsed.version);
  if (!Number.isInteger(version) || version < 1) throw new Error("The backup has no version, so it cannot be read.");
  if (version > INSTANCE_VERSION) throw new Error(`The backup is from a newer ADBoard (version ${version}). Update this one first.`);
  const library = isObject(parsed.library) ? parsed.library : null;
  if (library && library.format !== LIBRARY_FORMAT) throw new Error("The library in the backup is damaged.");
  const settings = isObject(parsed.settings) ? parsed.settings : null;
  if (!library && !settings) throw new Error("The backup is empty.");
  return { exportedAt: typeof parsed.exportedAt === "string" ? parsed.exportedAt : "", library: library && JSON.stringify(library), settings };
}

/** What a restore does to one part (`crates/adboard-agent/src/instance.rs`). */
export interface RestorePart {
  id: string;
  added: number;
  changed: number;
  removed: number;
  kept: number;
  notes?: string[];
}

const PART_LABEL: Record<string, string> = {
  touchMacros: "Macros",
  shellScripts: "Shell scripts",
  browserSettings: "Browser settings",
  phones: "Phone names, notes and tags",
  groups: "Phone groups",
  wireless: "Wi-Fi phones",
  virtualDisplays: "Virtual display limit",
  keptDisplays: "Virtual displays that open again",
  monitoring: "Notification rules and health limits",
  automaticActions: "Automatic actions",
};
export const partLabel = (id: string) => PART_LABEL[id] ?? id;

/** "2 added, 1 stays as it is here". */
export function partText(part: RestorePart): string {
  const said = [
    part.added && `${part.added} added`,
    part.changed && (part.id === "monitoring" || part.id === "virtualDisplays" ? "set as in the backup" : `${part.changed} changed`),
    part.removed && `${part.removed} removed`,
    part.kept && (part.id === "monitoring" || part.id === "virtualDisplays" ? "stays as it is here" : `${part.kept} ${part.kept === 1 ? "stays as it is" : "stay as they are"} here`),
  ].filter(Boolean);
  return said.length ? said.join(", ") : "nothing to do";
}

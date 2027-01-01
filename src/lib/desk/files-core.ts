/** Pure helpers for the Files panel (no React): kinds, sizes, sorting, paths. */

export type FileKind = "folder" | "image" | "video" | "audio" | "archive" | "apk" | "doc" | "file";

export interface FileItem {
  name: string;
  path: string;
  dir: boolean;
  size: number;
  /** Seconds since 1970, 0 when unknown. */
  mtime: number;
}

const KINDS: Record<Exclude<FileKind, "folder" | "file">, string[]> = {
  image: ["jpg", "jpeg", "png", "gif", "webp", "bmp", "heic", "heif", "avif"],
  video: ["mp4", "mkv", "mov", "webm", "avi", "3gp", "m4v"],
  audio: ["mp3", "m4a", "aac", "wav", "flac", "ogg", "opus"],
  archive: ["zip", "rar", "7z", "tar", "gz"],
  apk: ["apk", "apks", "xapk"],
  doc: ["pdf", "txt", "md", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "csv", "json"],
};

export function fileKind(name: string, dir = false): FileKind {
  if (dir) return "folder";
  const ext = name.includes(".") ? name.split(".").pop()!.toLowerCase() : "";
  for (const [kind, list] of Object.entries(KINDS)) if (list.includes(ext)) return kind as FileKind;
  return "file";
}

export function formatSize(bytes: number): string {
  if (!bytes || bytes < 0) return "";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let value = bytes;
  let i = 0;
  while (value >= 1024 && i < units.length - 1) {
    value /= 1024;
    i += 1;
  }
  return `${i === 0 || value >= 10 ? Math.round(value) : value.toFixed(1)} ${units[i]}`;
}

export function formatDate(mtime: number, now = Date.now()): string {
  if (!mtime) return "";
  const date = new Date(mtime * 1000);
  const sameYear = date.getFullYear() === new Date(now).getFullYear();
  return date.toLocaleDateString(undefined, sameYear ? { month: "short", day: "numeric" } : { year: "numeric", month: "short", day: "numeric" });
}

export type SortKey = "name" | "size" | "date";

/** Folders first, then by key; stable and case-insensitive on names. */
export function sortItems(items: FileItem[], key: SortKey, desc = false): FileItem[] {
  const dir = desc ? -1 : 1;
  return [...items].sort((a, b) => {
    if (a.dir !== b.dir) return a.dir ? -1 : 1;
    let diff = 0;
    if (key === "size") diff = a.size - b.size;
    else if (key === "date") diff = a.mtime - b.mtime;
    if (diff === 0) diff = a.name.localeCompare(b.name, undefined, { numeric: true, sensitivity: "base" });
    return diff * dir;
  });
}

/** Where the picker opens: the folder of Files made for them. */
export const APK_FOLDER = "APKs";

/** What an install can use from a folder of Files: its folders, then its .apk files, by name. */
export function apkItems(entries: Omit<FileItem, "mtime">[]): FileItem[] {
  const usable = entries.filter((entry) => entry.dir || entry.name.toLowerCase().endsWith(".apk"));
  return sortItems(usable.map((entry) => ({ name: entry.name, path: entry.path, dir: entry.dir, size: entry.size, mtime: 0 })), "name");
}

export function parentPath(path: string): string {
  const parts = path.split("/").filter(Boolean);
  parts.pop();
  return path.startsWith("/") ? `/${parts.join("/")}` : parts.join("/");
}

export function joinPath(dir: string, name: string): string {
  return `${dir.replace(/\/+$/, "")}/${name}`.replace(/\/{2,}/g, "/");
}

export interface Crumb {
  label: string;
  path: string;
}

export function breadcrumbs(path: string, absolute: boolean): Crumb[] {
  const parts = path.split("/").filter(Boolean);
  const crumbs: Crumb[] = [{ label: absolute ? "/" : "PC", path: absolute ? "/" : "" }];
  let acc = absolute ? "" : "";
  for (const part of parts) {
    acc = absolute ? `${acc}/${part}` : acc ? `${acc}/${part}` : part;
    crumbs.push({ label: part, path: acc });
  }
  return crumbs;
}

/** Parse the agent's `filesDetail` output: `name\tdir\tsize\tmtime` per line. */
export function parseDetail(output: string, dir: string): FileItem[] {
  return output
    .split("\n")
    .filter((line) => line.trim())
    .map((line) => {
      const [name, isDir, size, mtime] = line.split("\t");
      return { name, path: joinPath(dir, name), dir: isDir === "1", size: Number(size) || 0, mtime: Number(mtime) || 0 };
    })
    .filter((item) => item.name);
}

/** Inclusive range of ids between two clicked rows (shift-click). */
export function rangeBetween(order: string[], a: string, b: string): string[] {
  const i = order.indexOf(a);
  const j = order.indexOf(b);
  if (i < 0 || j < 0) return [b];
  return order.slice(Math.min(i, j), Math.max(i, j) + 1);
}

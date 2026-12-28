"use client";

import { agentBaseUrl, agentFetch } from "@/lib/api/auth";
import { saveTextFile } from "@/lib/api/download";
import { httpErrorMessage } from "@/lib/api/http-error";
import { REPLACE_PHRASE, buildInstanceFile, instanceFileName, type InstanceFile, type RestorePart } from "@/lib/instance-core";
import { importWholeLibrary, libraryText, previewLibrary } from "@/lib/library";

/*
 * Full backup and restore. The settings are the agent's part: it decides what may leave, checks what comes in and backs
 * up the data folder first. The library goes through the same import as adboard-library.json.
 */

async function call<T>(method: "GET" | "POST", path: string, body?: unknown): Promise<T> {
  const base = agentBaseUrl();
  if (base === null) throw new Error("A full backup needs the ADBoard agent");
  const res = await agentFetch(`${base}/api/system/instance${path}`, {
    method,
    cache: "no-store",
    ...(body === undefined ? {} : { headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) }),
  });
  if (!res.ok) throw new Error(httpErrorMessage(res.status, await res.text(), `ADBoard said ${res.status}`));
  return (await res.json()) as T;
}

export async function exportInstance(): Promise<boolean> {
  const [library, settings] = await Promise.all([libraryText(), call<unknown>("GET", "")]);
  return saveTextFile(buildInstanceFile(library, settings), instanceFileName());
}

export type RestoreMode = "merge" | "replace";

/** What a restore would change. Throws when the file cannot be used; nothing is changed either way. */
export async function previewInstance(file: InstanceFile, mode: RestoreMode): Promise<RestorePart[]> {
  const library = file.library ? await previewLibrary(file.library, mode) : [];
  const settings = file.settings ? (await call<{ parts: RestorePart[] }>("POST", "/check", { settings: file.settings, mode })).parts : [];
  return [...library, ...settings];
}

export interface RestoreResult {
  /** Where the data from before is. */
  backup: string;
  /** Parts that could not be written, and why. */
  failed: string[];
}

export async function restoreInstance(file: InstanceFile, mode: RestoreMode): Promise<RestoreResult> {
  // Everything is checked once more before the first write.
  await previewInstance(file, mode);
  const { backup, failed } = await call<RestoreResult>("POST", "/restore", {
    // Without settings this only makes the backup.
    settings: file.settings ?? { version: 1 },
    mode,
    ...(mode === "replace" ? { confirm: REPLACE_PHRASE } : {}),
  });
  if (file.library) {
    try {
      await importWholeLibrary(file.library, mode, backup);
    } catch (error) {
      failed.push(`Library: ${error instanceof Error ? error.message : "not imported"}`);
    }
  }
  return { backup, failed };
}

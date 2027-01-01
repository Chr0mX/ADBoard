"use client";

import { useEffect, useState } from "react";
import { ChevronRight, Folder, Package, RefreshCw } from "lucide-react";
import { devicesClient } from "@/lib/api/client";
import { cn } from "@/lib/utils";
import type { Device } from "@/lib/devices/types";
import { installRows } from "@/lib/desk/install-rows";
import { APK_FOLDER, apkItems, breadcrumbs, formatSize, type FileItem } from "@/lib/desk/files-core";
import { ChoiceGroup } from "@/components/ui/choice-group";
import { PrimaryButton, ResultList, TargetChecks, picked, type ResultRow } from "@/components/adboard/desk/bits";
import { useSectionAllowed } from "@/components/adboard/desk/desk-context";

type Source = "upload" | "files";
const SOURCES: [Source, string][] = [
  ["upload", "Upload a file"],
  ["files", "This PC (Files)"],
];

/** Install an APK on the ticked phones: one from this browser, or one already in Files. The desktop page and the phone app both use it. */
export function InstallBox({
  devices,
  checked,
  onChange,
  onDone,
  rows,
  prompt,
}: {
  devices: Device[];
  checked: Set<string>;
  onChange: (next: Set<string>) => void;
  onDone: (rows: ResultRow[]) => void;
  rows: ResultRow[];
  /** What the empty upload box says. */
  prompt: string;
}) {
  // Files is the server's own: whoever cannot open it there is not offered it here.
  const filesAllowed = useSectionAllowed("files");
  const [wanted, setSource] = useState<Source>("upload");
  const source = filesAllowed ? wanted : "upload";
  const [file, setFile] = useState<File | null>(null);
  const [stored, setStored] = useState<FileItem | null>(null);
  const [busy, setBusy] = useState(false);
  const targets = picked(devices, checked);
  const ready = source === "files" ? stored : file;

  async function install() {
    const mode = targets.length > 1 ? "multi" : "selected";
    setBusy(true);
    try {
      if (source === "files" && stored) onDone(installRows(devices, checked, await devicesClient.installHostApk(mode, targets, stored.path)));
      else if (source === "upload" && file) onDone(installRows(devices, checked, await devicesClient.installApk(mode, targets, file)));
    } catch (error) {
      onDone([{ deviceId: "install", deviceName: "Install", state: "error", detail: error instanceof Error ? error.message : "Failed" }]);
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="flex flex-col gap-3">
      {filesAllowed && (
        <ChoiceGroup label="Where the APK is" className="flex flex-wrap gap-2" data-apk-source={source}>
          {SOURCES.map(([id, label]) => (
            <button
              key={id}
              type="button"
              role="radio"
              aria-checked={source === id}
              data-active={source === id}
              className="pc-toggle pc-toggle-md min-h-11 px-3 text-sm"
              onClick={() => setSource(id)}
            >
              {label}
            </button>
          ))}
        </ChoiceGroup>
      )}
      {source === "files" ? (
        <StoredApks chosen={stored} onChoose={setStored} />
      ) : (
        <label
          data-apk-drop
          className="flex min-h-28 cursor-pointer flex-col items-center justify-center rounded-xl border border-dashed border-[var(--pc-line)] p-4 text-center text-sm [overflow-wrap:anywhere]"
          onDragOver={(event) => event.preventDefault()}
          onDrop={(event) => {
            event.preventDefault();
            const next = event.dataTransfer.files[0];
            if (next) setFile(next);
          }}
        >
          {file ? file.name : prompt}
          <input type="file" accept=".apk" className="sr-only" onChange={(event) => setFile(event.target.files?.[0] ?? null)} />
        </label>
      )}
      <TargetChecks devices={devices} checked={checked} onChange={onChange} />
      <PrimaryButton disabled={!ready || busy || targets.length === 0} onClick={() => void install()}>
        {busy ? "INSTALLING…" : "INSTALL"}
      </PrimaryButton>
      <ResultList rows={rows} />
    </div>
  );
}

/** The folders and .apk files of Files on the ADBoard computer. */
function StoredApks({ chosen, onChoose }: { chosen: FileItem | null; onChoose: (item: FileItem) => void }) {
  const [path, setPath] = useState(APK_FOLDER);
  const [turn, setTurn] = useState(0);
  const key = `${turn}:${path}`;
  const [listed, setListed] = useState<{ key: string; items: FileItem[]; error: string }>({ key: "", items: [], error: "" });
  const loading = listed.key !== key;

  useEffect(() => {
    let live = true;
    devicesClient
      .listHostFiles(path)
      .then((entries) => live && setListed({ key, items: apkItems(entries), error: "" }))
      .catch((error: unknown) => live && setListed({ key, items: [], error: error instanceof Error && error.message ? error.message : "Could not open this folder" }));
    return () => {
      live = false;
    };
  }, [path, key]);

  const crumbs = breadcrumbs(path, false).map((crumb) => (crumb.path ? crumb : { ...crumb, label: "This PC" }));
  return (
    <div className="flex min-w-0 flex-col rounded-xl border border-[var(--pc-line)]" data-apk-files={path}>
      <div className="flex items-center gap-1 border-b border-[var(--pc-line)] px-2">
        <nav aria-label="APK folder" className="flex min-w-0 flex-1 flex-wrap items-center">
          {crumbs.map((crumb, index) => (
            <span key={crumb.path} className="flex min-w-0 items-center">
              {index > 0 && <ChevronRight className="size-3 shrink-0 text-[var(--pc-muted)]" aria-hidden />}
              <button
                type="button"
                aria-current={crumb.path === path ? "location" : undefined}
                className={cn("min-h-11 min-w-0 px-2 text-left text-sm [overflow-wrap:anywhere]", crumb.path === path ? "text-[var(--pc-ink)]" : "text-[var(--pc-accent)]")}
                onClick={() => setPath(crumb.path)}
              >
                {crumb.label}
              </button>
            </span>
          ))}
        </nav>
        <button
          type="button"
          aria-label="Refresh the APK list"
          className="inline-flex size-11 shrink-0 items-center justify-center text-[var(--pc-muted)]"
          onClick={() => setTurn((now) => now + 1)}
        >
          <RefreshCw className="size-4" aria-hidden />
        </button>
      </div>
      {loading ? (
        <p role="status" className="p-3 text-sm text-[var(--pc-muted)]">Loading…</p>
      ) : listed.error ? (
        <p role="alert" className="p-3 text-sm text-[var(--pc-warn)]">{listed.error}</p>
      ) : listed.items.length === 0 ? (
        <p className="p-3 text-sm text-[var(--pc-muted)]">No .apk files in this folder. Add one in Files, or choose Upload a file.</p>
      ) : (
        <ul className="max-h-72 overflow-y-auto p-1">
          {listed.items.map((item) => {
            const on = !item.dir && chosen?.path === item.path;
            const Icon = item.dir ? Folder : Package;
            return (
              <li key={item.path}>
                <button
                  type="button"
                  aria-pressed={item.dir ? undefined : on}
                  aria-label={item.dir ? `Open folder ${item.name}` : undefined}
                  className={cn(
                    "flex min-h-11 w-full min-w-0 items-center gap-3 rounded-lg border px-2 py-1.5 text-left text-sm text-[var(--pc-ink)]",
                    on ? "border-[var(--pc-accent)] bg-[var(--pc-panel)]" : "border-transparent hover:bg-[var(--pc-panel)]",
                  )}
                  onClick={() => (item.dir ? setPath(item.path) : onChoose(item))}
                >
                  <Icon className="size-4 shrink-0 text-[var(--pc-muted)]" aria-hidden />
                  <span className="min-w-0 flex-1 [overflow-wrap:anywhere]">{item.name}</span>
                  <span className="shrink-0 text-xs text-[var(--pc-muted)]">{item.dir ? "" : formatSize(item.size)}</span>
                </button>
              </li>
            );
          })}
        </ul>
      )}
      <p role="status" className="border-t border-[var(--pc-line)] px-3 py-2 text-xs text-[var(--pc-muted)] [overflow-wrap:anywhere]" data-apk-chosen>
        {chosen ? `Chosen: ${chosen.path}` : "Choose an APK."}
      </p>
    </div>
  );
}

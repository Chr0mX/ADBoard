"use client";

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { CheckSquare, ChevronRight, Download, FolderPlus, MoreHorizontal, RefreshCw, Search, Send, Trash2, Upload, X } from "lucide-react";
import { cn } from "@/lib/utils";
import { saveBlob } from "@/lib/api/download";
import { readUiState, writeUiState } from "@/lib/ui-state";
import { devicesClient } from "@/lib/api/client";
import type { Device } from "@/lib/devices/types";
import { breadcrumbs, joinPath, parentPath, parseDetail, rangeBetween, sortItems, type FileItem, type SortKey } from "@/lib/desk/files-core";
import { ChoiceGroup } from "@/components/ui/choice-group";
import { useDesk } from "@/components/adboard/desk/desk-context";
import { IphonesLeftOut, PanelFrame, TargetChecks, picked, useTargets } from "@/components/adboard/desk/bits";
import { FileList } from "@/components/adboard/desk/files/file-list";
import { BottomSheet } from "@/components/adboard-m/bottom-sheet";
import { compareTargets, shortNames } from "@/lib/ui/control-targets";
import { useBackCloses } from "@/hooks/use-back-closes";
import { useFocusTrap } from "@/hooks/use-focus-trap";
import { useMenuKeys } from "@/hooks/use-menu-keys";
import { BodyPortal, phoneSheetProps } from "@/components/ui/body-portal";
import {
  DIRECTION_ARROW,
  DIRECTION_LABEL,
  legFraction,
  transferLine,
  transferSummary,
  type Transfer,
  type TransferDirection,
} from "@/components/adboard/desk/files/transfer-core";

type Side = "pc" | "phone";
type Conflict = "rename" | "overwrite" | "skip";

/** What one transfer step gets to report progress and to be stopped. */
interface TransferCtl {
  signal: AbortSignal;
  /** Progress callback for leg `index` of `count` (a PC to phone copy has two: read from the PC, send to the phone). */
  leg: (index: number, count: number) => (done: number, total: number) => void;
}
interface TrackMeta {
  dir?: TransferDirection;
  sizeBytes?: number;
  legs?: number;
}

const PC_PLACES = ["", "Downloads", "APKs", "Recordings", "Screenshots"];
const PHONE_PLACES = ["/sdcard", "/sdcard/Download", "/sdcard/DCIM", "/sdcard/Pictures", "/sdcard/Movies"];
const STATE_KEY = "adboard-files-path";
const DRAG_TYPE = "application/x-adboard-files";

const message = (error: unknown, fallback: string) => (error instanceof Error && error.message ? error.message : fallback);

type Dialog = { kind: "rename"; side: Side; item: FileItem } | { kind: "folder"; side: Side } | { kind: "delete"; side: Side; items: FileItem[] } | null;

export function FilesPanel() {
  const desk = useDesk();
  const [checked, setChecked] = useTargets();
  const saved = useMemo(() => readUiState(STATE_KEY, { pc: "", phone: "/sdcard" }), []);
  const [paths, setPaths] = useState<Record<Side, string>>({ pc: saved.pc, phone: saved.phone || "/sdcard" });
  const [items, setItems] = useState<Record<Side, FileItem[]>>({ pc: [], phone: [] });
  const [errors, setErrors] = useState<Record<Side, string | null>>({ pc: null, phone: null });
  const [loading, setLoading] = useState<Record<Side, boolean>>({ pc: false, phone: false });
  const [selected, setSelected] = useState<Record<Side, Set<string>>>({ pc: new Set(), phone: new Set() });
  const [tab, setTab] = useState<Side>("phone");
  const [query, setQuery] = useState("");
  const [sort, setSort] = useState<SortKey>("name");
  const [conflict, setConflict] = useState<Conflict>("rename");
  const [transfers, setTransfers] = useState<Transfer[]>([]);
  const [menu, setMenu] = useState<{ side: Side; item: FileItem; x: number; y: number } | null>(null);
  const [dialog, setDialog] = useState<Dialog>(null);
  const [dropping, setDropping] = useState<Side | null>(null);
  const [selectMode, setSelectMode] = useState(false);
  const [options, setOptions] = useState(false);
  const anchor = useRef<Record<Side, string | null>>({ pc: null, phone: null });
  const nextId = useRef(1);
  const phone = picked(desk.devices, checked).find((device) => device.status === "online") ?? desk.activeDevice;
  const phoneId = phone?.id;
  // Speed and time left move on their own while something runs.
  const [now, setNow] = useState(() => Date.now());
  const anyRunning = transfers.some((t) => t.state === "running");
  useEffect(() => {
    if (!anyRunning) return;
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [anyRunning]);

  useEffect(() => {
    writeUiState(STATE_KEY, { pc: paths.pc, phone: paths.phone });
  }, [paths]);

  const load = useCallback(
    async (side: Side) => {
      setLoading((l) => ({ ...l, [side]: true }));
      try {
        let list: FileItem[];
        if (side === "pc") {
          const entries = await devicesClient.listHostFiles(paths.pc);
          list = entries.map((e) => ({ name: e.name, path: e.path, dir: e.dir, size: e.size, mtime: 0 }));
        } else {
          if (!phone) {
            setItems((s) => ({ ...s, phone: [] }));
            return;
          }
          let response = await devicesClient.runCommand([phone], "filesDetail", paths.phone);
          if (response.results[0] && !response.results[0].ok && /unknown device operation/i.test(response.results[0].error || "")) {
            response = await devicesClient.runCommand([phone], "files", paths.phone);
            const plain = (response.results[0]?.output || "").split("\n").filter(Boolean).map((l) => `${l.replace(/\/$/, "")}\t${l.endsWith("/") ? 1 : 0}\t0\t0`);
            response.results[0] = { ...response.results[0], output: plain.join("\n") };
          }
          const result = response.results[0];
          if (!result?.ok) throw new Error(result?.error || "Could not list phone files");
          list = parseDetail(result.output || "", paths.phone);
        }
        setItems((s) => ({ ...s, [side]: list }));
        setErrors((e) => ({ ...e, [side]: null }));
        // Drop selections of files that no longer exist.
        setSelected((s) => {
          const keep = new Set([...s[side]].filter((p) => list.some((i) => i.path === p)));
          return keep.size === s[side].size ? s : { ...s, [side]: keep };
        });
      } catch (error) {
        setErrors((e) => ({ ...e, [side]: message(error, "Could not list files") }));
        setItems((s) => ({ ...s, [side]: [] }));
      } finally {
        setLoading((l) => ({ ...l, [side]: false }));
      }
    },
    // phone identity, not object identity, decides a reload
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [paths.pc, paths.phone, phoneId],
  );
  useEffect(() => {
    void load("pc");
  }, [load]);
  useEffect(() => {
    void load("phone");
  }, [load]);

  const visible = useCallback(
    (side: Side) => {
      const q = query.trim().toLowerCase();
      const list = q ? items[side].filter((i) => i.name.toLowerCase().includes(q)) : items[side];
      return sortItems(list, sort, sort !== "name");
    },
    [items, query, sort],
  );

  const open = (side: Side, item: FileItem) => {
    if (item.dir) {
      setPaths((p) => ({ ...p, [side]: item.path }));
      setSelected((s) => ({ ...s, [side]: new Set() }));
    } else toggle(side, item, false);
  };
  function toggle(side: Side, item: FileItem, shift: boolean) {
    const order = visible(side).map((i) => i.path);
    setSelected((s) => {
      const next = new Set(s[side]);
      if (shift && anchor.current[side]) for (const p of rangeBetween(order, anchor.current[side]!, item.path)) next.add(p);
      else if (next.has(item.path)) next.delete(item.path);
      else next.add(item.path);
      return { ...s, [side]: next };
    });
    anchor.current[side] = item.path;
  }

  /**
   * Run one transfer step with a visible row (progress, speed, time left, Cancel); the list reloads afterwards.
   * `work` gets a signal that Cancel aborts and a progress callback per leg of the operation.
   */
  const track = useCallback(
    async (label: string, work: (ctl: TransferCtl) => Promise<string | void>, after?: Side, meta: TrackMeta = {}) => {
      const id = nextId.current++;
      const controller = new AbortController();
      const set = (patch: Partial<Transfer>) => setTransfers((t) => t.map((x) => (x.id === id ? { ...x, ...patch } : x)));
      const ctl: TransferCtl = {
        signal: controller.signal,
        leg: (index, count) => (done, total) => set({ fraction: legFraction(index, count, done, total) }),
      };
      setTransfers((t) => [
        ...t.slice(-19),
        { id, label, state: "running", dir: meta.dir ?? "other", startedAt: Date.now(), sizeBytes: meta.sizeBytes, legs: meta.legs, cancel: () => controller.abort() },
      ]);
      try {
        const detail = await work(ctl);
        set({ state: "done", detail: detail || undefined, retry: undefined, cancel: undefined, fraction: 1, endedAt: Date.now() });
        return true;
      } catch (error) {
        const stopped = controller.signal.aborted;
        set({
          state: stopped ? "cancelled" : "error",
          detail: stopped ? "Stopped. A file already handed to the phone may still finish." : message(error, "Failed"),
          retry: () => void track(label, work, after, meta),
          cancel: undefined,
          endedAt: Date.now(),
        });
        return false;
      } finally {
        if (after) void load(after);
      }
    },
    [load],
  );

  const targets = (): Device[] => picked(desk.devices, checked).filter((d) => d.status === "online");

  const sendToPhone = useCallback(
    async (files: Array<{ path: string; name: string; size?: number }>) => {
      const to = targets();
      if (to.length === 0) {
        setTransfers((t) => [...t, { id: nextId.current++, label: "Send to phone", state: "error", dir: "to-phone", startedAt: Date.now(), detail: "No online phone is selected." }]);
        return;
      }
      const dest = paths.phone.endsWith("/") ? paths.phone : `${paths.phone}/`;
      for (const file of files) {
        await track(
          `${file.name} → ${to.length === 1 ? to[0].name : `${to.length} phones`}`,
          async (ctl) => {
            const blob = await devicesClient.fetchHostFile(file.path, { signal: ctl.signal, onProgress: ctl.leg(0, 2) });
            const response = await devicesClient.pushToDevices(to, new File([blob], file.name), dest, conflict, { signal: ctl.signal, onProgress: ctl.leg(1, 2) });
            const bad = response.results.filter((r) => !r.ok);
            if (bad.length) throw new Error(bad.map((r) => `${r.deviceName}: ${r.error}`).join("; "));
            return response.results.map((r) => r.output).filter(Boolean).join("; ");
          },
          "phone",
          { dir: "to-phone", legs: 2, sizeBytes: file.size },
        );
      }
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [paths.phone, conflict, checked, desk.devices, track],
  );

  const pullToPc = useCallback(
    async (files: Array<{ path: string; name: string; size?: number }>) => {
      if (!phone) return;
      for (const file of files) {
        await track(
          `${file.name} → PC ${paths.pc || "files"}`,
          async (ctl) => {
            const blob = await devicesClient.pullFromDevice(phone.id, file.path, { signal: ctl.signal, onProgress: ctl.leg(0, 2) });
            await devicesClient.uploadHostFile(new File([blob], file.name), paths.pc || "Downloads", { signal: ctl.signal, onProgress: ctl.leg(1, 2), conflict });
            return "Saved on this computer";
          },
          "pc",
          { dir: "to-pc", legs: 2, sizeBytes: file.size },
        );
      }
    },
    [phone, paths.pc, conflict, track],
  );

  const upload = (side: Side, files: FileList | null) => {
    if (!files?.length) return;
    for (const file of Array.from(files)) {
      if (side === "pc") {
        void track(
          `Upload ${file.name}`,
          async (ctl) => void (await devicesClient.uploadHostFile(file, paths.pc || "Downloads", { signal: ctl.signal, onProgress: ctl.leg(0, 1), conflict })),
          "pc",
          { dir: "to-pc", legs: 1, sizeBytes: file.size },
        );
      } else {
        const to = targets();
        const dest = paths.phone.endsWith("/") ? paths.phone : `${paths.phone}/`;
        void track(
          `Upload ${file.name}`,
          async (ctl) => {
            const response = await devicesClient.pushToDevices(to, file, dest, conflict, { signal: ctl.signal, onProgress: ctl.leg(0, 1) });
            const bad = response.results.filter((r) => !r.ok);
            if (bad.length) throw new Error(bad.map((r) => r.error).join("; "));
            return response.results[0]?.output;
          },
          "phone",
          { dir: "to-phone", legs: 1, sizeBytes: file.size },
        );
      }
    }
  };

  const remove = async (side: Side, list: FileItem[]) => {
    for (const item of list) {
      await track(
        `Delete ${item.name}`,
        async () => {
          if (side === "pc") await devicesClient.deleteHostFile(item.path);
          else {
            const r = (await devicesClient.runCommand([phone!], "delete", item.path)).results[0];
            if (!r?.ok) throw new Error(r?.error || "Delete failed");
          }
        },
        side,
      );
    }
    setSelected((s) => ({ ...s, [side]: new Set() }));
  };

  const rename = (side: Side, item: FileItem, name: string) =>
    track(
      `Rename ${item.name}`,
      async () => {
        const dest = joinPath(parentPath(item.path), name);
        if (side === "pc") await devicesClient.hostFileOp("rename", item.path, dest);
        else {
          const r = (await devicesClient.runCommand([phone!], "rename", item.path, dest)).results[0];
          if (!r?.ok) throw new Error(r?.error || "Rename failed");
        }
      },
      side,
    );

  const makeFolder = (side: Side, name: string) =>
    track(
      `New folder ${name}`,
      async () => {
        const path = joinPath(paths[side], name);
        if (side === "pc") await devicesClient.hostFileOp("mkdir", path);
        else {
          const r = (await devicesClient.runCommand([phone!], "mkdir", path)).results[0];
          if (!r?.ok) throw new Error(r?.error || "Could not create folder");
        }
      },
      side,
    );

  const thumbLoader = useCallback(
    (side: Side) => (item: FileItem) => (side === "pc" ? devicesClient.fetchHostFile(item.path) : devicesClient.pullFromDevice(phoneId!, item.path)),
    [phoneId],
  );

  const onDropTo = (side: Side) => (event: React.DragEvent) => {
    event.preventDefault();
    setDropping(null);
    if (event.dataTransfer.files.length && !event.dataTransfer.getData(DRAG_TYPE)) {
      upload(side, event.dataTransfer.files);
      return;
    }
    const raw = event.dataTransfer.getData(DRAG_TYPE);
    if (!raw) return;
    try {
      const drag = JSON.parse(raw) as { side: Side; files: Array<{ path: string; name: string; size?: number }> };
      if (drag.side === side) return;
      void (side === "phone" ? sendToPhone(drag.files) : pullToPc(drag.files));
    } catch {
      /* not ours */
    }
  };

  const renderPane = (side: Side) => {
    const sel = selected[side];
    const list = visible(side);
    const chosen = items[side].filter((i) => sel.has(i.path));
    const absolute = side === "phone";
    const places = side === "pc" ? PC_PLACES : PHONE_PLACES;
    // Both sides can be on screen at once, so each control says whose files it is about.
    const where = side === "pc" ? "this PC" : (phone?.name ?? "the phone");
    const files = chosen.filter((i) => !i.dir);
    return (
      <section
        key={side}
        data-file-pane={side}
        onDragOver={(event) => {
          event.preventDefault();
          setDropping(side);
        }}
        onDragLeave={() => setDropping(null)}
        onDrop={onDropTo(side)}
        className={cn(
          "min-w-0 flex-col rounded-xl border bg-[var(--pc-panel)] p-2 lg:flex lg:min-h-0 lg:p-3",
          tab === side ? "flex" : "hidden",
          dropping === side ? "border-[var(--pc-signal)]" : "border-[var(--pc-line)]",
        )}
      >
        <header className="mb-2 flex min-w-0 items-center gap-2">
          <h3 className="shrink-0 t-heading max-lg:hidden">{side === "pc" ? "This PC" : phone?.name ?? "Phone"}</h3>
          <nav aria-label={`Folder on ${where}`} className="flex min-w-0 flex-1 items-center gap-0.5 overflow-hidden text-meta text-[var(--pc-muted)]">
            {breadcrumbs(paths[side], absolute).map((crumb, i, all) => (
              <span key={crumb.path || "root"} className={cn("flex min-w-0 items-center", i < all.length - 2 && "max-md:hidden")}>
                {i > 0 && <ChevronRight className="size-3 shrink-0" aria-hidden />}
                <button type="button" className="min-h-6 min-w-6 truncate px-0.5 hover:text-[var(--pc-ink)] pointer-coarse:min-w-11" onClick={() => setPaths((p) => ({ ...p, [side]: crumb.path }))}>
                  {crumb.label}
                </button>
              </span>
            ))}
          </nav>
          <button type="button" aria-label={`Refresh ${where}`} className="grid size-11 shrink-0 place-items-center rounded-lg lg:size-9" onClick={() => void load(side)}>
            <RefreshCw className={cn("size-4", loading[side] && "animate-spin")} aria-hidden />
          </button>
        </header>
        <div className="mb-2 flex min-w-0 gap-1 overflow-x-auto pb-1">
          {places.map((place) => (
            <button
              key={place || "root"}
              type="button"
              aria-label={`Go to ${place ? place.split("/").pop() : "Root"} on ${where}`}
              className={cn("h-11 shrink-0 rounded-lg px-3 text-xs lg:h-8 lg:px-2 pointer-coarse:min-w-11", paths[side] === place ? "text-[var(--pc-ink)]" : "text-[var(--pc-muted)]")}
              onClick={() => setPaths((p) => ({ ...p, [side]: place }))}
            >
              {place ? place.split("/").pop() : "Root"}
            </button>
          ))}
        </div>
        {sel.size > 0 ? (
          <div data-selection-bar className="mb-2 flex min-w-0 flex-wrap max-lg:flex-nowrap items-center gap-1 rounded-lg bg-[var(--pc-signal)]/12 px-2 py-1 max-lg:sticky max-lg:top-0 max-lg:z-10 max-lg:bg-[var(--pc-panel)] max-lg:shadow-md">
            <span className="mr-auto text-sm">{sel.size} selected</span>
            <button type="button" className="inline-flex h-11 items-center lg:h-9 gap-1 px-2 text-xs" disabled={files.length === 0} onClick={() => void (side === "pc" ? sendToPhone(files) : pullToPc(files))}>
              {side === "pc" ? <Send className="size-4" aria-hidden /> : <Download className="size-4" aria-hidden />}
              <span className="lg:hidden">{side === "pc" ? "Send" : "Save"}</span>
              <span className="max-lg:hidden">{side === "pc" ? "Send to phone" : "Save to PC"}</span>
            </button>
            {side === "pc" && (
              <button type="button" className="inline-flex h-11 items-center lg:h-9 gap-1 px-2 text-xs" disabled={files.length === 0} onClick={() => files.forEach((f) => void devicesClient.fetchHostFile(f.path).then((b) => saveBlob(b, f.name)))}>
                <Download className="size-4" aria-hidden /> <span className="max-lg:hidden">Download</span>
              </button>
            )}
            <button type="button" className="inline-flex h-11 items-center lg:h-9 gap-1 px-2 text-xs text-[var(--pc-warn)]" onClick={() => setDialog({ kind: "delete", side, items: chosen })}>
              <Trash2 className="size-4" aria-hidden /> <span className="max-lg:sr-only">Delete</span>
            </button>
            <button type="button" aria-label={`Clear selection on ${where}`} className="grid size-11 place-items-center lg:size-9" onClick={() => setSelected((s) => ({ ...s, [side]: new Set() }))}>
              <X className="size-4" aria-hidden />
            </button>
          </div>
        ) : (
          <div className="mb-2 flex min-w-0 items-center gap-1">
            <label className="flex h-11 min-w-0 flex-1 items-center gap-2 rounded-lg border lg:h-9 border-[var(--pc-line)] px-2 text-sm">
              <Search className="size-4 shrink-0 text-[var(--pc-muted)]" aria-hidden />
              <input value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Filter" aria-label={`Filter files on ${where}`} className="min-w-0 flex-1 bg-transparent outline-none" />
            </label>
            <select aria-label={`Sort files on ${where} by`} value={sort} onChange={(e) => setSort(e.target.value as SortKey)} className="h-9 rounded-lg border border-[var(--pc-line)] bg-transparent px-1 text-xs max-lg:hidden">
              <option value="name">Name</option>
              <option value="date">Newest</option>
              <option value="size">Largest</option>
            </select>
            <button type="button" aria-pressed={selectMode} aria-label="Select files" className={cn("grid size-11 shrink-0 place-items-center rounded-lg lg:hidden", selectMode && "pc-toggle")} data-pressed={selectMode ? "true" : undefined} onClick={() => setSelectMode((v) => !v)}>
              <CheckSquare className="size-5" aria-hidden />
            </button>
            <button type="button" aria-label={`New folder on ${where}`} className="grid size-11 shrink-0 place-items-center rounded-lg lg:size-9" onClick={() => setDialog({ kind: "folder", side })}>
              <FolderPlus className="size-4" aria-hidden />
            </button>
            <label className="grid size-11 shrink-0 cursor-pointer place-items-center rounded-lg pointer-fine:lg:size-9" title="Upload">
              <Upload className="size-4" aria-hidden />
              <span className="sr-only">Upload files to {where}</span>
              <input
                type="file"
                multiple
                className="sr-only"
                onChange={(e) => {
                  upload(side, e.target.files);
                  e.target.value = "";
                }}
              />
            </label>
          </div>
        )}
        {errors[side] && <p role="alert" className="mb-2 text-xs text-[var(--pc-warn)]">{errors[side]}</p>}
        {side === "phone" && !phone ? (
          // Control may drive only iPhones, which have no files here: pick the phone in place.
          <div className="flex flex-col gap-3 px-2 py-6 text-sm" data-files-pick-phone>
            <p className="text-center text-[var(--pc-muted)]">{desk.devices.length > 0 ? "Tick a phone to see its files." : "No phone selected."}</p>
            {desk.devices.length > 0 ? <TargetChecks devices={desk.devices} checked={checked} onChange={setChecked} /> : <IphonesLeftOut />}
          </div>
        ) : (
          <div className="overflow-x-hidden lg:min-h-0 lg:flex-1 lg:overflow-y-auto">
            {paths[side] && paths[side] !== "/sdcard" && paths[side] !== "/" && (
              <button type="button" className="mb-1 flex h-10 w-full items-center gap-2 rounded-lg px-2 text-sm text-[var(--pc-muted)]" onClick={() => setPaths((p) => ({ ...p, [side]: parentPath(p[side]) || (side === "phone" ? "/sdcard" : "") }))}>
                ← Up one folder
              </button>
            )}
            <FileList
              key={`${side}:${paths[side]}`}
              items={list}
              cacheKey={side === "pc" ? "pc" : `phone:${phoneId}`}
              selected={sel}
              selecting={sel.size > 0 || selectMode}
              onToggle={(item, shift) => toggle(side, item, shift)}
              onOpen={(item) => open(side, item)}
              onMenu={(item, x, y) => setMenu({ side, item, x, y })}
              loadThumb={thumbLoader(side)}
              emptyText={loading[side] ? "Loading…" : query ? "Nothing matches the filter." : "This folder is empty. Drop files here or use Upload."}
              onDragStart={(event, item) => {
                const group = sel.has(item.path) ? chosen.filter((i) => !i.dir) : [item];
                event.dataTransfer.setData(DRAG_TYPE, JSON.stringify({ side, files: group.map((i) => ({ path: i.path, name: i.name, size: i.size })) }));
              }}
            />
          </div>
        )}
      </section>
    );
  };

  const running = transfers.filter((t) => t.state === "running").length;
  const failed = transfers.filter((t) => t.state === "error").length;

  return (
    <PanelFrame title="Files" panel="files" clean titleClassName="max-lg:hidden">
      <div className="flex min-w-0 items-center gap-2">
        <ChoiceGroup kind="tabs" label="Location" className="flex min-w-0 rounded-lg border border-[var(--pc-line)] p-0.5 lg:hidden">
          {(["pc", "phone"] as Side[]).map((side) => (
            <button key={side} type="button" role="tab" aria-selected={tab === side} className={cn("h-11 max-w-36 truncate px-4 text-sm", tab === side && "pc-toggle")} data-pressed={tab === side ? "true" : undefined} onClick={() => { setTab(side); setSelectMode(false); }}>
              {side === "pc" ? "This PC" : phone?.name ?? "Phone"}
            </button>
          ))}
        </ChoiceGroup>
        <button type="button" aria-label="Options" className="ml-auto grid size-11 shrink-0 place-items-center rounded-lg lg:hidden" onClick={() => setOptions(true)}>
          <MoreHorizontal className="size-5" aria-hidden />
        </button>
        <label className="ml-auto flex items-center gap-2 text-xs text-[var(--pc-muted)] max-lg:hidden">
          If a file exists
          <select value={conflict} onChange={(e) => setConflict(e.target.value as Conflict)} className="h-9 pointer-coarse:h-11 rounded-lg border border-[var(--pc-line)] bg-transparent px-1 text-xs text-[var(--pc-ink)]">
            <option value="rename">Keep both</option>
            <option value="overwrite">Replace</option>
            <option value="skip">Skip</option>
          </select>
        </label>
      </div>
      <div className="grid min-w-0 gap-4 lg:min-h-0 lg:flex-1 lg:grid-cols-2">{(["pc", "phone"] as Side[]).map(renderPane)}</div>
      {desk.devices.length > 1 && (
        <details className="rounded-xl border max-lg:hidden border-[var(--pc-line)] bg-[var(--pc-panel)] p-3">
          <summary className="cursor-pointer text-sm pointer-coarse:py-3" data-files-send-to>
            Send to: {shortNames(picked(desk.devices, checked)) || "no phone ticked"}
            {compareTargets(desk.devices, checked, desk.targets).state === "differs" && (
              <span className="text-[var(--pc-warn)]">. Not the same phones as Control</span>
            )}
          </summary>
          <div className="mt-2">
            <TargetChecks devices={desk.devices} checked={checked} onChange={setChecked} />
          </div>
        </details>
      )}
      {transfers.length > 0 && (
        <section aria-label="Transfers" data-transfer-tray className="rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)] p-3">
          <div className="mb-1 flex items-center justify-between gap-2">
            <h3 className="t-heading">{running ? `Working… (${running})` : failed ? `Transfers · ${failed} failed` : "Transfers"}</h3>
            <button type="button" className="pc-toggle pc-toggle-sm shrink-0 px-3 text-xs" onClick={() => setTransfers((t) => t.filter((x) => x.state === "running"))}>
              Clear
            </button>
          </div>
          <p role="status" className="sr-only">
            {transferSummary(transfers)}
          </p>
          <ul className="flex max-h-48 flex-col gap-2 overflow-y-auto text-xs">
            {transfers.map((t) => (
              <li key={t.id} className="flex min-w-0 flex-col gap-1" data-transfer-state={t.state}>
                <div className="flex min-w-0 items-center gap-2">
                  <span aria-hidden title={DIRECTION_LABEL[t.dir]} className="w-4 shrink-0 text-center text-[var(--pc-muted)]">
                    {DIRECTION_ARROW[t.dir]}
                  </span>
                  <span className="min-w-0 flex-1 truncate [@media(hover:none)]:whitespace-normal [@media(hover:none)]:break-words" title={t.label}>
                    {DIRECTION_LABEL[t.dir] && <span className="sr-only">{DIRECTION_LABEL[t.dir]}: </span>}
                    {t.label}
                  </span>
                  <span className={cn("shrink-0 tabular-nums", t.state === "done" && "text-[var(--pc-signal)]", t.state === "error" && "text-[var(--pc-warn)]", t.state === "cancelled" && "text-[var(--pc-muted)]")}>
                    {transferLine(t, now)}
                  </span>
                  {t.cancel && (
                    <button type="button" className="pc-toggle pc-toggle-sm shrink-0 px-3 text-xs" onClick={t.cancel} aria-label={`Cancel ${t.label}`}>
                      Cancel
                    </button>
                  )}
                  {t.retry && (
                    <button type="button" className="pc-toggle pc-toggle-sm shrink-0 px-3 text-xs" onClick={t.retry} aria-label={`Retry ${t.label}`}>
                      Retry
                    </button>
                  )}
                </div>
                {t.state === "running" && t.dir !== "other" && (
                  <progress className="h-1.5 w-full accent-[var(--pc-signal)]" max={1} value={t.fraction} aria-label={`${t.label} progress`} />
                )}
                {t.detail && t.state !== "running" && (
                  <p className="truncate pl-6 text-meta text-[var(--pc-muted)] [@media(hover:none)]:whitespace-normal [@media(hover:none)]:break-words" title={t.detail}>
                    {t.detail}
                  </p>
                )}
              </li>
            ))}
          </ul>
        </section>
      )}
      <div className="h-20 shrink-0 lg:hidden" aria-hidden />
      {options && (
        <BottomSheet title="Files options" onClose={() => setOptions(false)}>
          <div className="flex flex-col gap-4 p-4 text-sm">
            <label className="flex items-center justify-between gap-3">
              If a file exists
              <select value={conflict} onChange={(e) => setConflict(e.target.value as Conflict)} className="h-11 rounded-lg border border-[var(--pc-line)] bg-transparent px-2">
                <option value="rename">Keep both</option>
                <option value="overwrite">Replace</option>
                <option value="skip">Skip</option>
              </select>
            </label>
            <label className="flex items-center justify-between gap-3">
              Sort by
              <select value={sort} onChange={(e) => setSort(e.target.value as SortKey)} className="h-11 rounded-lg border border-[var(--pc-line)] bg-transparent px-2">
                <option value="name">Name</option>
                <option value="date">Newest</option>
                <option value="size">Largest</option>
              </select>
            </label>
            {desk.devices.length > 1 && <TargetChecks devices={desk.devices} checked={checked} onChange={setChecked} />}
          </div>
        </BottomSheet>
      )}
      {menu && <RowMenu menu={menu} phoneOnline={!!phone} onClose={() => setMenu(null)} onPick={(action) => {
        const { side, item } = menu;
        setMenu(null);
        if (action === "open") open(side, item);
        else if (action === "select") toggle(side, item, false);
        else if (action === "send") void sendToPhone([{ path: item.path, name: item.name, size: item.size }]);
        else if (action === "save") void pullToPc([{ path: item.path, name: item.name, size: item.size }]);
        else if (action === "download") void devicesClient.fetchHostFile(item.path).then((b) => saveBlob(b, item.name)).catch((e) => void track(`Download ${item.name}`, async () => { throw e; }));
        else if (action === "rename") setDialog({ kind: "rename", side, item });
        else if (action === "delete") setDialog({ kind: "delete", side, items: [item] });
      }} />}
      {dialog && (
        <TextDialog
          dialog={dialog}
          onClose={() => setDialog(null)}
          onSubmit={(value) => {
            const d = dialog;
            setDialog(null);
            if (d.kind === "rename") void rename(d.side, d.item, value);
            else if (d.kind === "folder") void makeFolder(d.side, value);
          }}
          onConfirmDelete={() => {
            const d = dialog;
            setDialog(null);
            if (d.kind === "delete") void remove(d.side, d.items);
          }}
        />
      )}
    </PanelFrame>
  );
}

function RowMenu({ menu, phoneOnline, onClose, onPick }: { menu: { side: Side; item: FileItem; x: number; y: number }; phoneOnline: boolean; onClose: () => void; onPick: (action: string) => void }) {
  const { side, item } = menu;
  const entries: Array<[string, string, boolean]> = [
    [item.dir ? "Open folder" : "Select", item.dir ? "open" : "select", true],
    [side === "pc" ? "Send to phone" : "Save to PC", side === "pc" ? "send" : "save", !item.dir && (side === "pc" ? phoneOnline : true)],
    ["Download", "download", side === "pc" && !item.dir],
    ["Rename", "rename", side === "pc" || phoneOnline],
    ["Delete", "delete", side === "pc" || phoneOnline],
  ];
  const menuRef = useRef<HTMLDivElement>(null);
  useMenuKeys(menuRef, onClose);
  useBackCloses(onClose);
  const left = Math.max(8, Math.min(menu.x - 180, (typeof window === "undefined" ? 800 : window.innerWidth) - 196));
  return (
    <BodyPortal>
    <div className="fixed inset-0 z-[var(--z-menu)]" onClick={onClose} role="presentation" {...phoneSheetProps()}>
      <div
        ref={menuRef}
        role="menu"
        aria-label={`Actions for ${item.name}`}
        onClick={(e) => e.stopPropagation()}
        style={{ left, top: Math.min(menu.y, (typeof window === "undefined" ? 600 : window.innerHeight) - 240) }}
        className="absolute w-48 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)] p-1 shadow-xl max-lg:!fixed max-lg:!inset-x-2 max-lg:!bottom-2 max-lg:!top-auto max-lg:!left-2 max-lg:w-auto"
      >
        <p className="truncate px-3 py-1 text-meta text-[var(--pc-muted)] lg:hidden">{item.name}</p>
        {entries.filter(([, , on]) => on).map(([label, action]) => (
          <button key={action} role="menuitem" type="button" className={cn("flex h-11 w-full items-center px-3 text-left text-sm lg:h-9", action === "delete" && "text-[var(--pc-warn)]")} onClick={() => onPick(action)}>
            {label}
          </button>
        ))}
      </div>
    </div>
    </BodyPortal>
  );
}

function TextDialog({ dialog, onClose, onSubmit, onConfirmDelete }: { dialog: NonNullable<Dialog>; onClose: () => void; onSubmit: (value: string) => void; onConfirmDelete: () => void }) {
  const [value, setValue] = useState(dialog.kind === "rename" ? dialog.item.name : "");
  const formRef = useRef<HTMLFormElement>(null);
  useFocusTrap(formRef);
  useBackCloses(onClose);
  const valid = value.trim().length > 0 && !/[\\/\0]/.test(value);
  const title = dialog.kind === "rename" ? "Rename" : dialog.kind === "folder" ? "New folder" : `Delete ${dialog.items.length === 1 ? dialog.items[0].name : `${dialog.items.length} items`}?`;
  return (
    <BodyPortal>
    <div className="fixed inset-0 z-[var(--z-menu)] grid place-items-end bg-black/40 p-2 lg:place-items-center" onClick={onClose} role="presentation" {...phoneSheetProps()}>
      <form
        ref={formRef}
        role="dialog"
        aria-modal="true"
        aria-label={title}
        onClick={(e) => e.stopPropagation()}
        onKeyDown={(e) => e.key === "Escape" && onClose()}
        onSubmit={(e) => {
          e.preventDefault();
          if (dialog.kind === "delete") onConfirmDelete();
          else if (valid) onSubmit(value.trim());
        }}
        className="flex w-full max-w-sm flex-col gap-3 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)] p-4"
      >
        <h3 className="t-heading break-words">{title}</h3>
        {dialog.kind === "delete" ? (
          <p className="text-sm text-[var(--pc-muted)]">This cannot be undone{dialog.side === "phone" ? ", and Gallery will drop the files too" : ""}.</p>
        ) : (
          <input autoFocus value={value} onChange={(e) => setValue(e.target.value)} aria-label="Name" className="h-11 rounded-lg border border-[var(--pc-line)] bg-transparent px-3 text-sm" />
        )}
        <div className="flex justify-end gap-2">
          <button type="button" className="h-10 px-3 text-sm" onClick={onClose}>
            Cancel
          </button>
          <button type="submit" disabled={dialog.kind !== "delete" && !valid} className={cn("h-10 px-3 text-sm pc-toggle", dialog.kind === "delete" && "text-[var(--pc-warn)]")}>
            {dialog.kind === "delete" ? "Delete" : "OK"}
          </button>
        </div>
      </form>
    </div>
    </BodyPortal>
  );
}

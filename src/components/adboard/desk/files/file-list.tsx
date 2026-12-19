"use client";

import { useEffect, useRef, useState } from "react";
import { File as FileIcon, FileArchive, FileAudio, FileText, Folder, Image as ImageIcon, MoreVertical, Package, Video } from "lucide-react";
import { cn } from "@/lib/utils";
import { fileKind, formatDate, formatSize, type FileItem, type FileKind } from "@/lib/desk/files-core";

const ICONS: Record<FileKind, typeof FileIcon> = {
  folder: Folder,
  image: ImageIcon,
  video: Video,
  audio: FileAudio,
  archive: FileArchive,
  apk: Package,
  doc: FileText,
  file: FileIcon,
};

// Small global queue so a long folder does not fetch every picture at once.
const thumbCache = new Map<string, string>();
let thumbBusy = 0;
const thumbWaiting: Array<() => void> = [];
function thumbSlot(): Promise<() => void> {
  return new Promise((resolve) => {
    const start = () => {
      thumbBusy += 1;
      resolve(() => {
        thumbBusy -= 1;
        thumbWaiting.shift()?.();
      });
    };
    if (thumbBusy < 2) start();
    else thumbWaiting.push(start);
  });
}

const THUMB_MAX_BYTES = 6 * 1024 * 1024;

function Thumb({ item, cacheKey, load }: { item: FileItem; cacheKey: string; load: (item: FileItem) => Promise<Blob> }) {
  const kind = fileKind(item.name, item.dir);
  const Icon = ICONS[kind];
  const ref = useRef<HTMLSpanElement>(null);
  const key = `${cacheKey}:${item.path}:${item.mtime}:${item.size}`;
  const [url, setUrl] = useState<string | null>(() => thumbCache.get(key) ?? null);
  const wantsThumb = kind === "image" && item.size > 0 && item.size <= THUMB_MAX_BYTES && !/\.(heic|heif)$/i.test(item.name);

  useEffect(() => {
    if (!wantsThumb || url || !ref.current) return;
    let cancelled = false;
    const observer = new IntersectionObserver((entries) => {
      if (!entries.some((entry) => entry.isIntersecting)) return;
      observer.disconnect();
      void thumbSlot().then(async (release) => {
        try {
          if (cancelled) return;
          const blob = await load(item);
          const next = URL.createObjectURL(blob);
          thumbCache.set(key, next);
          if (!cancelled) setUrl(next);
        } catch {
          /* keep the icon */
        } finally {
          release();
        }
      });
    });
    observer.observe(ref.current);
    return () => {
      cancelled = true;
      observer.disconnect();
    };
  }, [wantsThumb, url, key, item, load]);

  return (
    <span ref={ref} className="grid size-11 shrink-0 place-items-center overflow-hidden rounded-lg bg-[var(--pc-ink)]/10 text-[var(--pc-muted)] ring-1 ring-inset ring-[var(--pc-ink)]/30">
      {url ? (
        // eslint-disable-next-line @next/next/no-img-element
        <img src={url} alt="" className="size-full object-cover" draggable={false} />
      ) : (
        <Icon className="size-5" aria-hidden />
      )}
    </span>
  );
}

export interface FileListProps {
  items: FileItem[];
  cacheKey: string;
  selected: Set<string>;
  onToggle: (item: FileItem, shift: boolean) => void;
  onOpen: (item: FileItem) => void;
  onMenu: (item: FileItem, x: number, y: number) => void;
  loadThumb: (item: FileItem) => Promise<Blob>;
  emptyText: string;
  selecting: boolean;
  onDragStart: (event: React.DragEvent, item: FileItem) => void;
}

export function FileList(props: FileListProps) {
  const { items, selected, selecting } = props;
  const press = useRef<number | null>(null);
  if (items.length === 0) {
    return <p className="px-2 py-8 text-center text-sm text-[var(--pc-muted)]">{props.emptyText}</p>;
  }
  return (
    <ul className="flex min-w-0 flex-col" role="listbox" aria-multiselectable="true">
      {items.map((item) => {
        const on = selected.has(item.path);
        const meta = [item.dir ? "" : formatSize(item.size), formatDate(item.mtime)].filter(Boolean).join(" · ");
        return (
          <li
            key={item.path}
            role="option"
            aria-selected={on}
            data-file-row
            draggable={!item.dir}
            onDragStart={(event) => props.onDragStart(event, item)}
            onContextMenu={(event) => {
              event.preventDefault();
              props.onMenu(item, event.clientX, event.clientY);
            }}
            onPointerDown={(event) => {
              if (event.pointerType !== "touch") return;
              press.current = window.setTimeout(() => {
                press.current = null;
                props.onToggle(item, false);
              }, 450);
            }}
            onPointerUp={() => press.current && window.clearTimeout(press.current)}
            onPointerLeave={() => press.current && window.clearTimeout(press.current)}
            className={cn(
              "flex min-h-12 min-w-0 items-center gap-2 rounded-lg px-2 py-1 lg:min-h-11",
              on ? "bg-[var(--pc-signal)]/12" : "hover:bg-[var(--pc-line)]/30",
            )}
          >
            <input
              type="checkbox"
              checked={on}
              aria-label={`Select ${item.name}`}
              onChange={() => undefined}
              onClick={(event) => props.onToggle(item, event.shiftKey)}
              className={cn("size-4 shrink-0 accent-[var(--pc-signal)]", !selecting && !on && "max-lg:hidden lg:opacity-40 lg:hover:opacity-100")}
            />
            <button
              type="button"
              className="flex min-w-0 flex-1 items-center gap-3 text-left"
              onClick={(event) => {
                if (selecting) props.onToggle(item, event.shiftKey);
                else props.onOpen(item);
              }}
            >
              <Thumb item={item} cacheKey={props.cacheKey} load={props.loadThumb} />
              <span className="min-w-0 flex-1">
                <span className="block truncate text-sm text-[var(--pc-ink)]">{item.name}</span>
                {meta && <span className="block truncate text-meta text-[var(--pc-muted)]">{meta}</span>}
              </span>
            </button>
            <button
              type="button"
              aria-label={`Actions for ${item.name}`}
              className="grid size-11 shrink-0 place-items-center rounded-lg text-[var(--pc-muted)] hover:text-[var(--pc-ink)]"
              onClick={(event) => {
                const box = event.currentTarget.getBoundingClientRect();
                props.onMenu(item, box.right, box.bottom);
              }}
            >
              <MoreVertical className="size-4" aria-hidden />
            </button>
          </li>
        );
      })}
    </ul>
  );
}

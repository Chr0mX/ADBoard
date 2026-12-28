"use client";

import { useEffect, useRef, useState, type RefObject } from "react";
import { badgeColor, loadAppIcon, loadAppMeta, type AppMeta } from "@/lib/api/app-icon";
import { nameFromPackage } from "@/lib/desk/apps";

/** A scanned app's name and icon, asked for when its row is on screen (the agent keeps them in `cache/app-icons`). */
export function useScannedApp<T extends HTMLElement>(serial: string | null, pkg: string, onMeta: (meta: AppMeta | null) => void) {
  const ref = useRef<T>(null);
  // Browsers without IntersectionObserver just load every row.
  const [seen, setSeen] = useState(() => typeof IntersectionObserver === "undefined");
  const [meta, setMeta] = useState<AppMeta | null>(null);
  const [iconUrl, setIconUrl] = useState<string | null>(null);

  useEffect(() => {
    const node = ref.current;
    if (!node || seen || typeof IntersectionObserver === "undefined") return;
    const observer = new IntersectionObserver((entries) => entries.some((e) => e.isIntersecting) && setSeen(true), { rootMargin: "40px" });
    observer.observe(node);
    return () => observer.disconnect();
  }, [seen]);

  useEffect(() => {
    if (!seen || !serial) return;
    let live = true;
    void loadAppMeta(serial, pkg).then((m) => {
      if (!live) return;
      setMeta(m);
      onMeta(m);
      if (m?.hasIcon) void loadAppIcon(serial, pkg).then((url) => live && setIconUrl(url));
    });
    return () => {
      live = false;
    };
    // onMeta changes every render; the lookup is keyed by package.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [seen, serial, pkg]);

  return { ref: ref as RefObject<T | null>, title: meta?.label || nameFromPackage(pkg), iconUrl };
}

/** Icon (or a letter), name and package id of a scanned app. */
export function ScannedAppText({ pkg, title, iconUrl }: { pkg: string; title: string; iconUrl: string | null }) {
  return (
    <>
      {iconUrl ? (
        // eslint-disable-next-line @next/next/no-img-element -- a blob URL from the agent
        <img src={iconUrl} alt="" aria-hidden className="size-7 shrink-0 rounded-md object-contain" data-app-row-icon />
      ) : (
        <span
          aria-hidden
          style={{ background: badgeColor(pkg) }}
          className="inline-flex size-7 shrink-0 items-center justify-center rounded-md text-xs font-semibold text-white"
          data-app-row-badge
        >
          {title[0] ?? "?"}
        </span>
      )}
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="truncate text-sm text-[var(--pc-ink)]" data-app-row-name>
          {title}
        </span>
        <span className="truncate font-mono text-meta text-[var(--pc-muted)]">{pkg}</span>
      </span>
    </>
  );
}

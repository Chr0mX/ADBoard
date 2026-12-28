"use client";

import { useEffect, useState } from "react";
import { devicesClient } from "@/lib/api/client";
import { discordLabel, type ShotTone } from "@/lib/macro/screenshot";
import type { FlowScreenshot } from "@/lib/macro/flow-types";
import { cn } from "@/lib/utils";

const TONE: Record<ShotTone, string> = {
  good: "bg-[var(--pc-accent-soft)] text-[var(--pc-accent)]",
  bad: "bg-[var(--pc-warn-soft)] text-[var(--pc-warn)]",
  plain: "bg-[var(--pc-line)] text-[var(--pc-muted)]",
};

/** What became of a screenshot on its way to Discord. Nothing when its step sends none. */
export function DiscordBadge({ shot }: { shot: Pick<FlowScreenshot, "discordStatus" | "discordReason"> }) {
  const label = discordLabel(shot);
  if (!label) return null;
  return (
    <span className={cn("rounded px-1.5 py-0.5 text-meta font-semibold", TONE[label.tone])} data-shot-discord={shot.discordStatus}>
      {label.text}
      {label.why && <span className="font-normal">: {label.why}</span>}
    </span>
  );
}

/** A small picture of a file in Files; press it to see all of it. The file needs the sign-in header, so no plain address. */
export function ScreenshotThumb({ path }: { path: string }) {
  const [state, setState] = useState<{ path: string; url?: string; error?: string } | null>(null);
  useEffect(() => {
    const stop = new AbortController();
    let url: string | undefined;
    devicesClient.fetchHostFile(path, { signal: stop.signal }).then(
      (blob) => {
        if (stop.signal.aborted) return;
        // A picture whatever the server called it, and never a page.
        url = URL.createObjectURL(new Blob([blob], { type: "image/png" }));
        setState({ path, url });
      },
      (error: unknown) => {
        if (!stop.signal.aborted) setState({ path, error: error instanceof Error ? error.message : "Could not load it" });
      },
    );
    return () => {
      stop.abort();
      if (url) URL.revokeObjectURL(url);
    };
  }, [path]);
  const shown = state?.path === path ? state : null;
  if (!shown) return <p className="text-meta text-[var(--pc-muted)]">Loading the screenshot…</p>;
  if (!shown.url) {
    return (
      <p className="text-meta text-[var(--pc-muted)]" data-shot-missing>
        The screenshot cannot be shown. It may have been moved or deleted. ({shown.error})
      </p>
    );
  }
  return (
    <a href={shown.url} target="_blank" rel="noreferrer" className="inline-flex self-start" aria-label="Open the screenshot">
      {/* A blob of this page: nothing for next/image to optimize. */}
      {/* eslint-disable-next-line @next/next/no-img-element */}
      <img
        src={shown.url}
        alt="Screenshot saved by the macro"
        className="max-h-40 max-w-40 rounded-lg border border-[var(--pc-line)] object-contain"
        onError={() => setState({ path, error: "not a picture" })}
        data-shot-thumb
      />
    </a>
  );
}

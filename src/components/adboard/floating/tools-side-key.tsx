"use client";

import { useRef } from "react";
import { useToolsBand } from "@/components/adboard/floating/use-tools-band";
import { fitBand } from "@/lib/ui/tools-layout";

const HEIGHT = 76;
/** Wider than the key drawn, so it is easy to hit. */
const HIT_WIDTH = 44;

/** Folded tools: a key on the screen edge. Tap it, or pull it toward the screen. */
export function ToolsSideKey({ onOpen }: { onOpen: () => void }) {
  const band = useToolsBand(HIT_WIDTH);
  const startX = useRef<number | null>(null);
  const place = band
    ? fitBand({
        preferredTop: Math.round(band.top + (band.bottom - band.top) * 0.4),
        height: HEIGHT,
        top: band.top,
        bottom: band.bottom,
        blocked: band.blocked,
        minHeight: HIT_WIDTH,
      })
    : null;
  return (
    <button
      type="button"
      data-tools-side-key
      data-floating-panel="controls"
      aria-label="Show tools"
      className="pc-side-key pointer-events-auto"
      style={{ top: place?.top ?? "40%", height: HEIGHT }}
      onClick={onOpen}
      onPointerDown={(event) => {
        startX.current = event.clientX;
      }}
      onPointerUp={(event) => {
        if (startX.current !== null && startX.current - event.clientX > 16) onOpen();
        startX.current = null;
      }}
      onPointerCancel={() => {
        startX.current = null;
      }}
    >
      <span aria-hidden>Tools</span>
    </button>
  );
}

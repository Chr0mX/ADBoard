"use client";

import { useId, useRef } from "react";
import { useMovable } from "@/components/adboard/floating/use-movable";
import { useToolsBand } from "@/components/adboard/floating/use-tools-band";
import { fitBand } from "@/lib/ui/tools-layout";

const HEIGHT = 76;
/** Wider than the key drawn, so it is easy to hit. */
const HIT_WIDTH = 44;
/** How far it is pulled toward the screen before the tools open. */
const PULL = 16;

/** Folded tools: a key on the screen edge. Tap it, or pull it toward the screen; drag it along the edge to move it. */
export function ToolsSideKey({ onOpen }: { onOpen: () => void }) {
  const band = useToolsBand(HIT_WIDTH);
  const startX = useRef<number | null>(null);
  const keyRef = useRef<HTMLButtonElement>(null);
  const hintId = useId();
  const movable = useMovable("key", band, keyRef, () => {
    // Moving along the edge is not pulling.
    startX.current = null;
  });
  const { onPointerDown, onPointerUp, onPointerCancel, ...moving } = movable.handlers;
  const place = band
    ? fitBand({
        preferredTop: movable.preferredTop(Math.round(band.top + (band.bottom - band.top) * 0.4), HEIGHT),
        height: HEIGHT,
        top: band.top,
        bottom: band.bottom,
        blocked: band.blocked,
        minHeight: HIT_WIDTH,
      })
    : null;
  return (
    <button
      ref={keyRef}
      type="button"
      data-tools-side-key
      data-floating-panel="controls"
      aria-label="Show tools"
      aria-describedby={hintId}
      className="pc-side-key pointer-events-auto"
      style={{ top: place?.top ?? "40%", height: HEIGHT }}
      onClick={() => {
        if (!movable.wasMoved()) onOpen();
      }}
      {...moving}
      onPointerDown={(event) => {
        startX.current = event.clientX;
        onPointerDown(event);
      }}
      onPointerUp={(event) => {
        const pulled = startX.current !== null && startX.current - event.clientX > PULL;
        startX.current = null;
        onPointerUp(event);
        if (pulled) onOpen();
      }}
      onPointerCancel={() => {
        startX.current = null;
        onPointerCancel();
      }}
    >
      <span aria-hidden>Tools</span>
      <b id={hintId} className="sr-only font-normal">
        Drag it along the edge, or use the arrow keys, to move it.
      </b>
    </button>
  );
}

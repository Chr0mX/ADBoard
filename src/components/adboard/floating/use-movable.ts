"use client";

import { useRef, useState, type KeyboardEvent, type PointerEvent, type RefObject } from "react";
import type { ToolsBand } from "@/components/adboard/floating/use-tools-band";
import { useStoredString } from "@/hooks/use-stored-flag";
import { appKey } from "@/lib/ui/app-key";
import { TOOLS_PLACE_KEY, clampTop, parsePlaces, placeFor, shareFromTop, topFromShare, withPlace, type ToolsPart } from "@/lib/ui/tools-layout";

/** A press that moves less than this is a press. */
const SLOP = 6;
/** One arrow key. */
const STEP = 24;

/** Lets a part of the Tools chrome be moved up and down its edge, and remembers where for this screen width. */
export function useMovable(part: ToolsPart, band: ToolsBand | null, box: RefObject<HTMLElement | null>, onMoveStart?: () => void) {
  const [raw, setRaw] = useStoredString(appKey(TOOLS_PLACE_KEY));
  const places = parsePlaces(raw);
  const share = band ? placeFor(places, part, band.width) : null;
  const [dragged, setDragged] = useState<number | null>(null);
  const drag = useRef<{ id: number; startY: number; startTop: number; moved: boolean } | null>(null);
  // The click that ends a drag must not also press what was dragged.
  const justMoved = useRef(false);

  const save = (top: number) => {
    if (!band || !box.current) return;
    setRaw(withPlace(places, part, band.width, shareFromTop(top, band, box.current.offsetHeight)));
  };

  const handlers = {
    onPointerDown: (event: PointerEvent<HTMLElement>) => {
      justMoved.current = false;
      if (!band || !box.current || (event.pointerType === "mouse" && event.button !== 0)) return;
      drag.current = { id: event.pointerId, startY: event.clientY, startTop: box.current.getBoundingClientRect().top, moved: false };
    },
    onPointerMove: (event: PointerEvent<HTMLElement>) => {
      const now = drag.current;
      if (!now || now.id !== event.pointerId || !band || !box.current) return;
      const dy = event.clientY - now.startY;
      if (!now.moved) {
        if (Math.abs(dy) < SLOP) return;
        now.moved = true;
        // From here on the finger may leave the part.
        event.currentTarget.setPointerCapture?.(event.pointerId);
        onMoveStart?.();
      }
      setDragged(clampTop(now.startTop + dy, band, box.current.offsetHeight));
    },
    onPointerUp: (event: PointerEvent<HTMLElement>) => {
      const now = drag.current;
      drag.current = null;
      if (!now?.moved || now.id !== event.pointerId) return;
      justMoved.current = true;
      // From the finger, not from the page: the last move may not be drawn yet. What is in the way there is stepped
      // around when it is drawn.
      if (band && box.current) save(clampTop(now.startTop + event.clientY - now.startY, band, box.current.offsetHeight));
      setDragged(null);
    },
    onPointerCancel: () => {
      drag.current = null;
      setDragged(null);
    },
    onKeyDown: (event: KeyboardEvent<HTMLElement>) => {
      if (!band || !box.current) return;
      const top = box.current.getBoundingClientRect().top;
      const to = { ArrowUp: top - STEP, ArrowDown: top + STEP, Home: band.top, End: band.bottom }[event.key];
      if (to === undefined) return;
      event.preventDefault();
      event.stopPropagation();
      onMoveStart?.();
      save(to);
    },
  };

  return {
    handlers,
    /** Where it wants to be: under the finger, where it was put, or `start`. */
    preferredTop: (start: number, height: number) => dragged ?? (share === null || !band ? start : topFromShare(share, band, height)),
    /** Changes whenever `preferredTop` may answer something else. */
    version: `${dragged ?? ""}/${share ?? ""}`,
    /** 0 to 100, for a slider's value. */
    percent: share === null ? null : Math.round(share * 100),
    /** True once after a drag: ask it in `onClick`. */
    wasMoved: () => {
      const moved = justMoved.current;
      justMoved.current = false;
      return moved;
    },
  };
}

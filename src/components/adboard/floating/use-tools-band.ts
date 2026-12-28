"use client";

import { useCallback, useEffect, useState } from "react";
import { FLOAT_RECLAMP_EVENT } from "@/lib/ui/tools-layout";

/** The phone layout's bottom taskbar (with its safe-area padding), if shown. */
const BOTTOM_CHROME_SELECTOR = "[data-mobile-bottom-chrome], [data-device-nav-bar]";
/** Page chrome whose buttons the tools must not cover. */
const BLOCKING_SELECTOR = "[data-grid-bar], [data-grid-options]";

export interface ToolsBand {
  /** Highest and lowest usable y. */
  top: number;
  bottom: number;
  /** The viewport's width: a moved part is remembered for it. */
  width: number;
  /** Vertical ranges at the right edge to stay off. */
  blocked: Array<[number, number]>;
}

/** Safe-area insets in px, from a hidden probe's computed padding (env() is always resolved there). */
function safeInsets() {
  const probe = document.createElement("div");
  probe.style.cssText =
    "position:fixed;visibility:hidden;pointer-events:none;padding:env(safe-area-inset-top,0px) env(safe-area-inset-right,0px) env(safe-area-inset-bottom,0px) 0";
  document.body.appendChild(probe);
  const style = getComputedStyle(probe);
  const insets = {
    top: Number.parseFloat(style.paddingTop) || 0,
    right: Number.parseFloat(style.paddingRight) || 0,
    bottom: Number.parseFloat(style.paddingBottom) || 0,
  };
  probe.remove();
  return insets;
}

function measure(columnWidth: number): ToolsBand {
  const viewport = window.visualViewport;
  const offsetTop = Math.round(viewport?.offsetTop ?? 0);
  // Same rule as the app shell (useVisualViewportLock): an iOS Home Screen app
  // can report a visual viewport taller than the area it accepts taps in.
  const height = Math.round(
    Math.min(
      ...[viewport?.height, window.innerHeight, document.documentElement.clientHeight].filter(
        (n): n is number => typeof n === "number" && n > 0,
      ),
    ),
  );
  const width = Math.round(viewport?.width ?? window.innerWidth);
  const insets = safeInsets();
  const shown = (selector: string) =>
    [...document.querySelectorAll<HTMLElement>(selector)]
      .map((element) => element.getBoundingClientRect())
      .filter((rect) => rect.width > 0 && rect.height > 0);
  // Measured from the bar itself: it grows with pins and with the safe area.
  const chromeTop = Math.min(offsetTop + height - insets.bottom, ...shown(BOTTOM_CHROME_SELECTOR).map((rect) => rect.top));
  const columnLeft = width - insets.right - columnWidth;
  return {
    top: Math.round(offsetTop + insets.top + 8),
    bottom: Math.round(chromeTop - 8),
    width,
    blocked: shown(BLOCKING_SELECTOR)
      .filter((rect) => rect.right > columnLeft)
      .map((rect) => [Math.round(rect.top - 8), Math.round(rect.bottom + 8)]),
  };
}

/** The room a box `columnWidth` wide has at the right edge. `null` until first measured. */
export function useToolsBand(columnWidth: number): ToolsBand | null {
  const [band, setBand] = useState<ToolsBand | null>(null);
  const update = useCallback(() => {
    const next = measure(columnWidth);
    setBand((now) => (now && JSON.stringify(now) === JSON.stringify(next) ? now : next));
  }, [columnWidth]);

  useEffect(() => {
    // The first look waits a frame, so the page under this portal has been laid out.
    const first = window.requestAnimationFrame(update);
    window.addEventListener("resize", update);
    window.addEventListener("orientationchange", update);
    window.addEventListener(FLOAT_RECLAMP_EVENT, update);
    window.visualViewport?.addEventListener("resize", update);
    window.visualViewport?.addEventListener("scroll", update);
    // The page chrome may mount after this portal, and the bar changes height with pins.
    const observer = typeof ResizeObserver === "function" ? new ResizeObserver(update) : null;
    const late = window.setTimeout(() => {
      document.querySelectorAll(BOTTOM_CHROME_SELECTOR).forEach((element) => observer?.observe(element));
      update();
    }, 400);
    return () => {
      window.cancelAnimationFrame(first);
      window.clearTimeout(late);
      observer?.disconnect();
      window.removeEventListener("resize", update);
      window.removeEventListener("orientationchange", update);
      window.removeEventListener(FLOAT_RECLAMP_EVENT, update);
      window.visualViewport?.removeEventListener("resize", update);
      window.visualViewport?.removeEventListener("scroll", update);
    };
  }, [update]);

  return band;
}

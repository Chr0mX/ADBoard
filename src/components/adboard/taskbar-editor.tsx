"use client";

import { useSyncExternalStore } from "react";
import { usePipSupport } from "@/hooks/use-picture-in-picture";
import { Switch } from "@/components/ui/switch";
import { useTaskbarHidden } from "@/hooks/use-taskbar-hidden";
import { useTaskbarPins } from "@/hooks/use-taskbar-pins";
import {
  HIDEABLE_NAV_IDS,
  HIDEABLE_NAV_LABELS,
  TASKBAR_TOOL_IDS,
  TASKBAR_TOOL_LABELS,
  moveTaskbarPin,
  type TaskbarToolId,
} from "@/lib/ui/taskbar-pins";

/** Unpin every tool (beside the editor's title). */
export function TaskbarReset() {
  const { pins, resetPins } = useTaskbarPins();
  return (
    <button type="button" className="pc-toggle pc-toggle-sm" disabled={pins.length === 0} onClick={resetPins} aria-label="Unpin every tool from the taskbar">
      Reset
    </button>
  );
}

/**
 * The one editor of the phone taskbar: which tools are pinned, which of its own buttons show, and the order. Settings
 * (desktop and phone) and the phone app's Taskbar sheet show it. Pin mode in the Tools panel changes the same pins in
 * place, through the same hook.
 */
export function TaskbarEditor() {
  const { pins, setPins, togglePin, atLimit } = useTaskbarPins();
  const { hidden, toggleHidden } = useTaskbarHidden();
  const support = useBrowserSupport();
  const unavailable = (id: TaskbarToolId) => (id === "fullscreen" && !support.fullscreen) || (id === "pip" && !support.pip);
  return (
    <div className="flex flex-col gap-2" data-taskbar-editor>
      <p className="text-xs text-[var(--pc-muted)]">Tools pinned beside Back, Home, Recent and Minimize, which always stay.</p>
      <div className="grid gap-x-3 sm:grid-cols-2">
        {TASKBAR_TOOL_IDS.map((id) => {
          const pinned = pins.includes(id);
          const full = !pinned && atLimit;
          return (
            <label key={id} className="pc-choice-row justify-between" aria-disabled={full || undefined}>
              <span>
                {TASKBAR_TOOL_LABELS[id]}
                {unavailable(id) && <span className="block text-xs text-[var(--pc-muted)]">Not available in this browser</span>}
              </span>
              <Switch checked={pinned} disabled={full} onChange={() => togglePin(id)} data-settings-pin={id} />
            </label>
          );
        })}
      </div>
      <div className="flex flex-col gap-1" data-settings-hide-nav>
        <h4 className="t-label text-[var(--pc-ink)]">Show on the bar</h4>
        {HIDEABLE_NAV_IDS.map((id) => (
          <label key={id} className="pc-choice-row justify-between">
            <span>{HIDEABLE_NAV_LABELS[id]}</span>
            <Switch checked={!hidden.includes(id)} onChange={() => toggleHidden(id)} data-settings-nav={id} />
          </label>
        ))}
      </div>
      {pins.length > 1 && (
        <div className="flex flex-col gap-1" data-settings-pin-order>
          <h4 className="t-label text-[var(--pc-ink)]">Order (left to right)</h4>
          {pins.map((id, index) => (
            <div key={id} className="flex items-center justify-between gap-2 text-sm text-[var(--pc-ink)]" data-pin-order-row={id}>
              <span>
                {index + 1}. {TASKBAR_TOOL_LABELS[id]}
              </span>
              <span className="flex gap-1">
                {([-1, 1] as const).map((step) => (
                  <button
                    key={step}
                    type="button"
                    className="pc-toggle pc-toggle-sm"
                    disabled={step < 0 ? index === 0 : index === pins.length - 1}
                    aria-label={`Move ${TASKBAR_TOOL_LABELS[id]} ${step < 0 ? "earlier" : "later"}`}
                    onClick={() => setPins(moveTaskbarPin(pins, id, step))}
                  >
                    {step < 0 ? "Up" : "Down"}
                  </button>
                ))}
              </span>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

/** What this browser can do. Read without a setState effect; safe during static prerender. */
const noSubscribe = () => () => {};
const readFullscreen = () => document.fullscreenEnabled === true;

function useBrowserSupport() {
  const fullscreen = useSyncExternalStore(noSubscribe, readFullscreen, () => true);
  const mounted = useSyncExternalStore(noSubscribe, () => true, () => false);
  const video = usePipSupport().mode !== "unsupported";
  const pip = !mounted || video || "documentPictureInPicture" in window;
  return { fullscreen, pip };
}

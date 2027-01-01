"use client";

import { Check, ChevronDown, PanelRight, Pin } from "lucide-react";
import { useRef } from "react";
import { SwitchRow } from "@/components/ui/switch";
import { ForcePortraitControl, RotateHint } from "@/components/adboard/force-portrait";
import type { ToolsView } from "@/components/adboard/floating/tools-model";
import { PageList, PinSummary, QualityPicker, StreamReadout, ToolKey } from "@/components/adboard/floating/tools-parts";
import { panelKeys } from "@/lib/ui/tools-layout";
import { cn } from "@/lib/utils";

/** How far the handle is pulled down before the panel folds. */
const FOLD_DRAG = 40;

/** Tools as a panel along the bottom: stream switches on the left, tool keys on the right. */
export function ToolsConsole({ view }: { view: ToolsView }) {
  const { tools, stream, pin, pages } = view;
  const dragY = useRef<number | null>(null);
  const quiet = tools.quiet;
  return (
    <div className="pc-tools-viewport">
      <section
        aria-label="Tools"
        className="pc-console pc-tools-surface pointer-events-auto"
        data-control-panel-float
        data-floating-panel="controls"
        data-tools-layout="console"
      >
        <div
          className="pc-console-head"
          onPointerDown={(event) => {
            dragY.current = event.clientY;
          }}
          onPointerUp={(event) => {
            if (dragY.current !== null && event.clientY - dragY.current > FOLD_DRAG) view.hide();
            dragY.current = null;
          }}
          onPointerCancel={() => {
            dragY.current = null;
          }}
        >
          <button type="button" className="pc-console-grip" aria-label="Hide tools" onClick={view.hide} />
          {!pages.open && !pin.editing && (
            <button
              type="button"
              className="pc-console-switch"
              data-tools-layout-switch
              aria-label="Switch to the side rail"
              onClick={view.switchLayout}
            >
              <PanelRight className="size-4" aria-hidden />
              Side rail
            </button>
          )}
        </div>
        {pages.open ? (
          <PageList pages={pages} columns="grid-cols-3" />
        ) : (
          <>
            {pin.editing ? (
              <PinSummary pin={pin} long />
            ) : (
              (stream.available || stream.message) && (
                <div data-scrcpy-options-float className="flex flex-col gap-1">
                  {stream.available && <QualityPicker stream={stream} />}
                  <StreamReadout stream={stream} />
                </div>
              )
            )}
            {stream.available && !pin.editing && (
              <div className="border-b border-[var(--pc-line)] pb-1">
                <ForcePortraitControl portrait={view.portrait} disabled={stream.offline} look="switches" />
                <RotateHint ids={view.targetIds} className="px-1" />
              </div>
            )}
            <div className="pc-console-body">
              {stream.available && (
                <div className="pc-console-switches">
                  <SwitchRow
                    label="Audio"
                    checked={stream.audio.on}
                    disabled={stream.audio.disabled || pin.editing}
                    onChange={(event) => stream.audio.set(event.target.checked)}
                    data-scrcpy-audio
                  />
                  <SwitchRow
                    label="Screen off"
                    checked={stream.screenOff.on}
                    disabled={stream.screenOff.disabled || pin.editing}
                    onChange={(event) => stream.screenOff.set(event.target.checked)}
                    data-scrcpy-screen
                  />
                  <SwitchRow
                    label="Stay awake"
                    aria-label="Stay awake: keeps the phone awake while connected"
                    checked={stream.stayAwake.on}
                    disabled={stream.stayAwake.disabled || pin.editing}
                    onChange={(event) => stream.stayAwake.set(event.target.checked)}
                    data-scrcpy-stay-awake
                  />
                  {quiet &&
                    (pin.editing ? (
                      <ToolKey item={quiet} row pin={pin} />
                    ) : (
                      <SwitchRow
                        label="Quiet"
                        aria-label={quiet.label}
                        checked={stream.quiet.on}
                        disabled={stream.quiet.disabled}
                        onChange={(event) => stream.quiet.set(event.target.checked)}
                        data-quiet-mode={stream.quiet.on ? "1" : "0"}
                      />
                    ))}
                </div>
              )}
              <div className="pc-console-keys" data-tools-grid data-taskbar-edit={pin.editing ? "1" : "0"}>
                {panelKeys().map((id) => {
                  const item = tools[id];
                  return item ? <ToolKey key={id} item={item} pin={pin} /> : null;
                })}
                {/* With no stream switches for it to stand with, Quiet is one more key. */}
                {!stream.available && quiet && <ToolKey item={quiet} pin={pin} />}
                <button
                  type="button"
                  className={cn("pc-key", pin.editing ? "pc-key-primary" : "pc-key-muted")}
                  data-taskbar-customize
                  aria-expanded={pin.editing}
                  aria-label={pin.editing ? "Done customizing the taskbar" : `Customize taskbar, ${pin.pins.length} pinned`}
                  onClick={() => pin.setEditing(!pin.editing)}
                >
                  {pin.editing ? <Check className="size-[1.125rem]" /> : <Pin className="size-[1.125rem] fill-current" />}
                  <span>{pin.editing ? "Done" : `${pin.pins.length} pinned`}</span>
                </button>
                {!pin.editing && (
                  <button type="button" className="pc-key pc-key-muted" aria-label="Hide tools" onClick={view.hide}>
                    <ChevronDown className="size-[1.125rem]" />
                    <span>Hide</span>
                  </button>
                )}
              </div>
            </div>
          </>
        )}
      </section>
    </div>
  );
}

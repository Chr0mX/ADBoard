"use client";

import { useState } from "react";
import { ArrowDown, ArrowRight, ArrowUp, ListPlus, Play, Square, Trash2 } from "lucide-react";
import { ConfirmDialog, EmptyState } from "@/components/adboard/desk/bits";
import { Card, GhostButton, IconButton } from "@/components/adboard/macros/fields";
import { addToQueue, clearQueue, moveInQueue, removeFromQueue, runQueue, stopQueue, useAutomation, useQueueError, useQueueProgress } from "@/lib/macro/automation-store";
import type { MacroTab } from "@/lib/macro/core";
import { openScheduleForm, showSchedulesOf } from "@/lib/macro/macros-nav";
import type { Device } from "@/lib/devices/types";
import { cn, sentenceCase } from "@/lib/utils";

const STATE_TONE: Record<string, string> = {
  running: "text-[var(--pc-accent)]",
  done: "text-[var(--pc-signal)]",
  failed: "text-[var(--pc-warn)]",
  skipped: "text-[var(--pc-warn)]",
};

/** The queue: macros played one after another, each on its own ticked phones. */
export function QueueView({ tabs, devices, onOpenMacro, onSchedules }: { tabs: MacroTab[]; devices: Device[]; onOpenMacro: (tabId: string) => void; onSchedules: () => void }) {
  const { queue } = useAutomation();
  const { progress, running } = useQueueProgress();
  const error = useQueueError();
  const [picked, setPicked] = useState("");
  const [confirmClear, setConfirmClear] = useState(false);
  const chosen = tabs.find((t) => t.id === picked) ?? tabs[0] ?? null;

  return (
    <div className="flex max-w-3xl flex-col gap-3" data-macro-queue>
      <Card
        title={`Queue (${queue.length})`}
        action={
          !running && queue.length > 0 ? (
            <GhostButton onClick={() => setConfirmClear(true)} data-macro-queue-clear>
              Clear queue
            </GhostButton>
          ) : undefined
        }
      >
        <p className="text-xs text-[var(--pc-muted)]">
          Plays each macro until its own stop condition, in this order, on the phones ticked in it. A macro that fails is noted and the queue moves on. It runs on ADBoard, with no browser open.
        </p>

        {queue.length === 0 ? (
          <EmptyState title="The queue is empty">Add macros below to play them back to back.</EmptyState>
        ) : (
          <ol className="flex flex-col gap-2" data-macro-queue-list>
            {queue.map((item, index) => {
              const tab = tabs.find((t) => t.id === item.tabId);
              const name = tab?.name ?? "Deleted macro";
              const place = `${name}, place ${index + 1}`;
              const state = progress?.states[item.id];
              const online = tab ? devices.filter((d) => d.status === "online" && tab.targetIds.includes(d.id)).length : 0;
              return (
                <li key={item.id} className="flex flex-wrap items-center gap-x-2 gap-y-1 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-paper)] px-3 py-2" data-macro-queue-item={name} data-state={state?.state ?? ""}>
                  <span className="w-5 shrink-0 text-sm text-[var(--pc-muted)]" aria-hidden>
                    {index + 1}
                  </span>
                  <span className="flex min-w-0 flex-1 basis-40 flex-col items-start">
                    {tab ? (
                      <button type="button" className="max-w-full truncate text-left text-sm font-medium text-[var(--pc-ink)] underline-offset-2 hover:underline" aria-label={`Open ${place}`} onClick={() => onOpenMacro(tab.id)}>
                        {name}
                      </button>
                    ) : (
                      <span className="text-sm text-[var(--pc-warn)]">{name}</span>
                    )}
                    <span className={cn("text-meta", tab && online > 0 ? "text-[var(--pc-muted)]" : "text-[var(--pc-warn)]")}>
                      {!tab
                        ? "It is skipped. Remove it."
                        : tab.targetIds.length === 0
                          ? "No phones ticked"
                          : `${tab.targetIds.length} phone${tab.targetIds.length === 1 ? "" : "s"} ticked, ${online} online`}
                    </span>
                    {state && (
                      <span className={cn("text-meta text-[var(--pc-muted)]", STATE_TONE[state.state])} aria-live="polite">
                        {sentenceCase(state.state)}
                        {state.detail ? `: ${state.detail}` : ""}
                      </span>
                    )}
                  </span>
                  <span className="ml-auto flex shrink-0">
                    <IconButton label={`Move up: ${place}`} onClick={() => moveInQueue(item.id, -1)} disabled={running || index === 0}>
                      <ArrowUp className="size-4" aria-hidden />
                    </IconButton>
                    <IconButton label={`Move down: ${place}`} onClick={() => moveInQueue(item.id, 1)} disabled={running || index === queue.length - 1}>
                      <ArrowDown className="size-4" aria-hidden />
                    </IconButton>
                    <IconButton label={`Remove from queue: ${place}`} onClick={() => removeFromQueue(item.id)} disabled={running} tone="danger">
                      <Trash2 className="size-4" aria-hidden />
                    </IconButton>
                  </span>
                </li>
              );
            })}
          </ol>
        )}

        {tabs.length > 0 && (
          <div className="flex flex-wrap items-end gap-2">
            <label className="flex min-w-0 flex-1 basis-48 flex-col gap-1 text-xs text-[var(--pc-muted)]">
              Macro to add
              <select
                value={chosen?.id ?? ""}
                disabled={running}
                onChange={(event) => setPicked(event.target.value)}
                className="h-11 w-full min-w-0 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-paper)] px-2 text-sm text-[var(--pc-ink)]"
                data-macro-queue-pick
              >
                {tabs.map((t) => (
                  <option key={t.id} value={t.id}>
                    {t.name}
                  </option>
                ))}
              </select>
            </label>
            <button type="button" className="pc-toggle pc-toggle-md inline-flex items-center gap-1.5" disabled={running || !chosen} onClick={() => chosen && addToQueue(chosen.id)} data-macro-queue-add>
              <ListPlus className="size-4" aria-hidden /> Add to queue
            </button>
          </div>
        )}

        {running ? (
          <button
            type="button"
            onClick={stopQueue}
            className="inline-flex min-h-11 items-center justify-center gap-2 rounded-xl bg-[var(--pc-warn)] px-4 text-sm font-semibold text-[var(--pc-on-warn)]"
            data-macro-queue-stop
          >
            <Square className="size-4" aria-hidden /> Stop queue
          </button>
        ) : (
          <button
            type="button"
            disabled={queue.length === 0}
            onClick={() => void runQueue()}
            className="inline-flex min-h-11 items-center justify-center gap-2 rounded-xl bg-[var(--pc-accent-fill)] px-4 text-sm font-semibold text-white disabled:opacity-50"
            data-macro-queue-run
          >
            <Play className="size-4" aria-hidden /> Run queue
          </button>
        )}
        {error && (
          <p role="alert" className="text-xs text-[var(--pc-warn)]" data-macro-queue-error>
            {error}
          </p>
        )}
      </Card>

      <button
        type="button"
        className="inline-flex min-h-11 items-center gap-1.5 self-start px-1 text-sm text-[var(--pc-accent)] underline-offset-2 hover:underline"
        onClick={() => {
          showSchedulesOf(null);
          openScheduleForm({ mode: "new", target: "queue" });
          onSchedules();
        }}
        data-macro-queue-schedule
      >
        Run this queue automatically <ArrowRight className="size-4" aria-hidden />
      </button>

      {confirmClear && (
        <ConfirmDialog
          title="Clear the queue?"
          body={`${queue.length === 1 ? "The macro in it is" : `All ${queue.length} entries are`} taken out of the queue. The macros themselves are kept.`}
          confirmLabel="Clear queue"
          onCancel={() => setConfirmClear(false)}
          onConfirm={() => {
            clearQueue();
            setConfirmClear(false);
          }}
        />
      )}
    </div>
  );
}

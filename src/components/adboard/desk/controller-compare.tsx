"use client";

import { useCallback, useEffect, useState } from "react";
import { Checkbox } from "@/components/ui/checkbox";
import { compareController, syncController, type Controller } from "@/lib/api/node";
import {
  KIND_LABEL,
  canMove,
  choices,
  moveText,
  replacesNewer,
  safePicks,
  syncKey,
  type SyncDirection,
  type SyncItem,
  type SyncKind,
  type SyncOutcome,
} from "@/lib/desk/controller-sync";
import { ModalFrame } from "@/components/adboard/desk/access-ui";
import { PrimaryButton } from "@/components/adboard/desk/bits";
import { Segmented } from "@/components/adboard/macros/fields";
import { cn } from "@/lib/utils";

const muted = "text-xs text-[var(--pc-muted)]";
const KINDS: SyncKind[] = ["macro", "script", "app", "group"];
const when = (at?: number) => (at ? new Date(at).toLocaleString([], { dateStyle: "short", timeStyle: "short" }) : null);

/** Macros, scripts, apps and script groups of this ADBoard beside another controller's, to move some either way. */
export function ControllerCompare({ controller, onClose }: { controller: Controller; onClose: () => void }) {
  const [items, setItems] = useState<SyncItem[] | null>(null);
  const [direction, setDirection] = useState<SyncDirection>("pull");
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState<{ direction: SyncDirection; items: SyncOutcome[] } | null>(null);

  const show = useCallback((next: SyncItem[], way: SyncDirection) => {
    setItems(next);
    setPicked(safePicks(next, way));
  }, []);
  useEffect(() => {
    let live = true;
    compareController(controller.id).then(
      (result) => live && show(result.items, "pull"),
      (failed: unknown) => live && setError(failed instanceof Error ? failed.message : "Could not compare"),
    );
    return () => {
      live = false;
    };
  }, [controller.id, show]);

  const again = async () => {
    setBusy(true);
    setError(null);
    try {
      show((await compareController(controller.id)).items, direction);
    } catch (failed) {
      setItems(null);
      setError(failed instanceof Error ? failed.message : "Could not compare");
    } finally {
      setBusy(false);
    }
  };

  const move = async () => {
    if (!items) return;
    setBusy(true);
    setError(null);
    setDone(null);
    try {
      const result = await syncController(controller.id, direction, choices(items, picked, direction));
      setDone({ direction, items: result.items });
      show((await compareController(controller.id)).items, direction);
    } catch (failed) {
      setError(failed instanceof Error ? failed.message : "Nothing was moved");
    } finally {
      setBusy(false);
    }
  };

  const movable = (items ?? []).filter((i) => canMove(i, direction));
  const same = (items ?? []).filter((i) => i.state === "same").length;
  const elsewhere = (items ?? []).length - movable.length - same;
  const count = movable.filter((i) => picked.has(syncKey(i))).length;
  const moved = done?.items.filter((o) => !o.why) ?? [];
  const refused = done?.items.filter((o) => o.why) ?? [];
  const toggle = (key: string) =>
    setPicked((now) => {
      const next = new Set(now);
      if (!next.delete(key)) next.add(key);
      return next;
    });

  return (
    <ModalFrame
      title={`Compare with ${controller.name}`}
      onClose={onClose}
      wide
      footer={
        <>
          <button type="button" className="pc-toggle pc-toggle-md" disabled={busy} onClick={() => void again()} data-compare-again>
            Compare again
          </button>
          <PrimaryButton disabled={busy || count === 0} onClick={() => void move()}>
            <span data-compare-move>
              {direction === "pull" ? "Pull" : "Push"} {count} item{count === 1 ? "" : "s"}
            </span>
          </PrimaryButton>
        </>
      }
    >
      <p className={muted}>
        Nothing moves until you press the button. The library that is changed keeps its earlier version (Versions, in Macros or Shell Automation). Which phones are ticked in a macro stays each controller&apos;s own.
      </p>
      <Segmented
        label="Move"
        name="compare-direction"
        value={direction}
        onChange={(next) => {
          setDirection(next);
          setDone(null);
          setPicked(safePicks(items ?? [], next));
        }}
        options={[
          { id: "pull", label: "From there to here", hint: `Take items from ${controller.name}` },
          { id: "push", label: "From here to there", hint: `Send items to ${controller.name}` },
        ]}
      />
      {error && (
        <p role="alert" className="rounded-lg bg-[var(--pc-warn-soft)] px-2 py-1.5 text-xs text-[var(--pc-warn)]" data-compare-error>
          {error}
        </p>
      )}
      {done && (
        <div role="status" className="flex flex-col gap-1 text-xs" data-compare-done>
          {moved.length > 0 && (
            <p className="text-[var(--pc-signal)]">
              {done.direction === "pull" ? "Pulled" : "Pushed"}: {moved.map((o) => o.name).join(", ")}.
            </p>
          )}
          {refused.map((o) => (
            <p key={syncKey(o)} className="text-[var(--pc-warn)]">
              {o.name || o.id}: {o.why}
            </p>
          ))}
        </div>
      )}
      {!items && !error && <p className={muted}>Reading both libraries…</p>}
      {items && movable.length === 0 && <p className="text-sm text-[var(--pc-ink)]">There is nothing to move this way.</p>}
      {KINDS.map((kind) => {
        const list = movable.filter((i) => i.kind === kind);
        if (!list.length) return null;
        return (
          <section key={kind} className="flex flex-col gap-1" data-compare-kind={kind}>
            <h3 className="text-sm font-medium text-[var(--pc-ink)]">{KIND_LABEL[kind]}</h3>
            <ul className="flex flex-col divide-y divide-[var(--pc-line)] border-y border-[var(--pc-line)]">
              {list.map((item) => {
                const key = syncKey(item);
                const source = direction === "pull" ? item.there : item.here;
                const target = direction === "pull" ? item.here : item.there;
                const risky = replacesNewer(item, direction);
                const dates = [when(source?.updatedAt) && `this one ${when(source?.updatedAt)}`, when(target?.updatedAt) && `the other ${when(target?.updatedAt)}`].filter(Boolean).join(", ");
                return (
                  <li key={key}>
                    <label className="flex min-h-11 cursor-pointer items-center gap-3 py-1.5" data-compare-item={key} data-state={item.state}>
                      <Checkbox checked={picked.has(key)} onChange={() => toggle(key)} aria-label={`Move ${item.name}`} />
                      <span className="flex min-w-0 flex-col">
                        <span className="truncate text-sm text-[var(--pc-ink)]">
                          {direction === "pull" ? (item.nameThere ?? item.name) : item.name}
                          {source?.size !== undefined && <span className={cn("ml-2", muted)}>{`${source.size} ${kind === "group" ? "phone" : "step"}${source.size === 1 ? "" : "s"}`}</span>}
                        </span>
                        <span className={cn("text-meta", risky ? "text-[var(--pc-warn)]" : "text-[var(--pc-muted)]")}>
                          {moveText(item, direction, controller.name)}
                          {dates ? ` · ${dates}` : ""}
                        </span>
                      </span>
                    </label>
                  </li>
                );
              })}
            </ul>
          </section>
        );
      })}
      {items && (same > 0 || elsewhere > 0) && (
        <p className={muted} data-compare-rest>
          {[same > 0 && `${same} the same on both`, elsewhere > 0 && `${elsewhere} only ${direction === "pull" ? "here" : `on ${controller.name}`}`].filter(Boolean).join(", ")}.
        </p>
      )}
    </ModalFrame>
  );
}

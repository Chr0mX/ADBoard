"use client";

import { useCallback, useEffect, useState } from "react";
import { useStoredString } from "@/hooks/use-stored-flag";
import { NO_AGENT, hasAgent } from "@/lib/events/client";
import { sizeText } from "@/lib/devices/display-size";
import {
  DEFAULTS_KEY,
  DEFAULT_SPEC,
  SIZE_PRESETS,
  parseDefaults,
  presetIdFor,
  serializeDefaults,
  specError,
  type VirtualDisplaySpec,
} from "@/lib/devices/virtual-display";
import {
  closeVirtualDisplay,
  getVirtualDisplayOverview,
  setVirtualDisplayLimit,
  type VirtualDisplayOverview,
} from "@/lib/devices/virtual-display-client";
import { CloseDisplaysDialog } from "@/components/adboard/close-displays-dialog";
import { SettingReset } from "@/components/ui/setting-reset";
import { SwitchRow } from "@/components/ui/switch";
import { cn } from "@/lib/utils";

const FIELD =
  "h-11 min-h-11 min-w-0 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-paper)] px-2 text-xs text-[var(--pc-ink)] outline-none focus-visible:border-[var(--pc-accent)]";

/**
 * Settings for virtual displays (independent Android screens on a phone):
 * how many each phone may have, what the Add dialog starts from, and the
 * displays that exist now.
 */
/** `bare`: no card frame or title (the desktop Settings pane supplies its own). */
export function VirtualDisplayCard({ bare = false }: { bare?: boolean } = {}) {
  const agent = hasAgent();
  const [overview, setOverview] = useState<VirtualDisplayOverview | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [rawDefaults, setRawDefaults] = useStoredString(DEFAULTS_KEY);
  const saved = parseDefaults(rawDefaults);
  const [edit, setEdit] = useState<VirtualDisplaySpec | null>(null);
  // Displays waiting for a yes before they close.
  const [closing, setClosing] = useState<VirtualDisplayOverview["displays"] | null>(null);
  const spec = edit ?? saved;
  const problem = specError(spec);

  const load = useCallback(async () => {
    try {
      setOverview(await getVirtualDisplayOverview());
      setError(null);
    } catch (e) {
      setError(e instanceof Error ? e.message : "ADBoard is not reachable");
    }
  }, []);

  useEffect(() => {
    if (!agent) return;
    const first = setTimeout(() => void load(), 0);
    const timer = setInterval(() => {
      if (document.visibilityState === "visible") void load();
    }, 10_000);
    return () => {
      clearTimeout(first);
      clearInterval(timer);
    };
  }, [agent, load]);

  async function act(work: () => Promise<unknown>) {
    setBusy(true);
    try {
      await work();
      await load();
    } catch (e) {
      setError(e instanceof Error ? e.message : "Failed");
    } finally {
      setBusy(false);
    }
  }

  const change = (patch: Partial<VirtualDisplaySpec>) => {
    const next = { ...spec, ...patch };
    setEdit(next);
    if (specError(next) === null) setRawDefaults(serializeDefaults(next));
  };

  const displays = overview?.displays ?? [];
  const nameOf = (display: VirtualDisplayOverview["displays"][number]) =>
    `${display.phoneName} (virtual ${display.index})${display.hostName ? ` on ${display.hostName}` : ""}`;
  const hosts = overview?.hosts ?? [];
  const limitValue = overview ? (overview.saved === null ? "default" : String(overview.saved)) : "default";

  return (
    <section
      className={bare ? "@container flex min-w-0 flex-col gap-3" : "@container flex min-w-0 flex-col gap-3 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)] p-4"}
      data-settings-virtual-display
    >
      <h3 className={bare ? "sr-only" : "t-heading text-[var(--pc-ink)]"}>Virtual displays</h3>
      <p className="text-xs text-[var(--pc-muted)]">
        An independent Android screen on a phone that runs its own apps. Add one from a phone&apos;s ⋯ menu in Control. Needs Android 13 or newer; no audio yet.
      </p>
      {!agent && <p className="text-xs text-[var(--pc-muted)]">{NO_AGENT}.</p>}
      {agent && !overview && <p className="text-xs text-[var(--pc-muted)]">{error ?? "Loading…"}</p>}

      {overview && (
        <label className="flex flex-col gap-2 py-1 @md:flex-row @md:items-center @md:justify-between">
          <span className="flex min-w-0 flex-col">
            <span className="text-sm text-[var(--pc-ink)]">Displays per phone</span>
            <span className="text-meta text-[var(--pc-muted)]">
              {hosts.length > 0 ? "For phones on this computer. " : ""}Each one is another video stream and encode on the phone. Lowering this keeps the ones that exist.
            </span>
          </span>
          <select
            className={cn(FIELD, "w-full @md:w-48 @md:shrink-0")}
            value={limitValue}
            disabled={busy}
            onChange={(e) => void act(() => setVirtualDisplayLimit(e.target.value === "default" ? null : Number(e.target.value)))}
            data-virtual-limit
          >
            <option value="default">Default ({overview.envLimit})</option>
            {Array.from({ length: overview.ceiling }, (_, i) => i + 1).map((n) => (
              <option key={n} value={n}>
                {n}
              </option>
            ))}
          </select>
        </label>
      )}

      {hosts.map((host) => (
        <p key={host.id} className={cn("text-meta", host.error ? "text-[var(--pc-warn)]" : "text-[var(--pc-muted)]")} data-virtual-host={host.id}>
          {host.error ?? `Phones on ${host.name}: ${host.limit ?? 1} per phone, set in ADBoard on that computer.`}
        </p>
      ))}

      <div className="flex flex-col gap-2" data-virtual-defaults>
        <h4 className="t-label text-[var(--pc-ink)]">New displays start as</h4>
        <label className="flex flex-col gap-1 text-xs text-[var(--pc-muted)]">
          Size of the new display
          <select
            className={FIELD}
            value={presetIdFor(spec)}
            onChange={(e) => {
              const p = SIZE_PRESETS.find((x) => x.id === e.target.value);
              if (p) change({ width: p.width, height: p.height, dpi: p.dpi });
            }}
          >
            {SIZE_PRESETS.map((p) => (
              <option key={p.id} value={p.id}>
                {p.label}
              </option>
            ))}
            {presetIdFor(spec) === "custom" && <option value="custom">Custom</option>}
          </select>
        </label>
        <div className="grid grid-cols-3 gap-2">
          {(["width", "height", "dpi"] as const).map((key) => (
            <label key={key} className="flex flex-col gap-1 text-xs text-[var(--pc-muted)]">
              {key === "dpi" ? "Density" : key === "width" ? "Width" : "Height"}
              <input className={FIELD} type="number" inputMode="numeric" value={spec[key]} onChange={(e) => change({ [key]: Number(e.target.value) })} />
            </label>
          ))}
        </div>
        <label className="flex flex-col gap-1 text-xs text-[var(--pc-muted)]">
          App to start (optional)
          <input
            className={FIELD}
            value={spec.startApp ?? ""}
            placeholder="org.mozilla.firefox"
            data-mono
            spellCheck={false}
            autoCapitalize="off"
            autoCorrect="off"
            onChange={(e) => change({ startApp: e.target.value })}
          />
        </label>
        <SwitchRow
          className="px-0!"
          label="Keep its apps when it closes"
          description="They move to the phone's own screen instead of closing."
          checked={spec.keepContent === true}
          onChange={(e) => change({ keepContent: e.target.checked })}
          data-virtual-default-keep
        />
        <SettingReset
          changed={serializeDefaults(spec) !== serializeDefaults(DEFAULT_SPEC)}
          name="New displays"
          to={`${sizeText(DEFAULT_SPEC.width, DEFAULT_SPEC.height, DEFAULT_SPEC.dpi)}, no app`}
          onReset={() => {
            setEdit(null);
            setRawDefaults(null);
          }}
        />
        <p className={cn("text-meta", problem ? "text-[var(--pc-warn)]" : "text-[var(--pc-muted)]")}>
          {problem ?? "Only for displays you add; the phones' own screens keep their size. The same in every browser. The Add dialog also remembers what you used last."}
        </p>
      </div>

      {overview && (
        <div className="flex flex-col gap-1" data-virtual-list>
          <div className="flex items-center justify-between gap-2">
            <h4 className="t-label text-[var(--pc-ink)]">Running now</h4>
            {displays.length > 1 && (
              <button
                type="button"
                className="pc-toggle pc-toggle-sm"
                disabled={busy}
                onClick={() => setClosing(displays)}
                data-virtual-close-all
              >
                Close all
              </button>
            )}
          </div>
          {displays.length === 0 && <p className="text-meta text-[var(--pc-muted)]">None.</p>}
          {displays.map((d) => (
            <div key={d.key} className="flex items-center justify-between gap-2 py-1" data-virtual-row={d.key}>
              <span className="flex min-w-0 flex-col">
                <span className="truncate text-sm text-[var(--pc-ink)]">
                  {nameOf(d)}
                </span>
                <span className="truncate text-meta text-[var(--pc-muted)]">
                  {sizeText(d.width, d.height, d.dpi)}{d.startApp ? `, ${d.startApp}` : ""}
                  {d.displayId !== null ? `, id ${d.displayId}` : ""}
                  {d.recreate ? ", opens again after a reconnect" : ""}
                </span>
              </span>
              <button
                type="button"
                className="pc-toggle pc-toggle-sm"
                disabled={busy}
                aria-label={`Close virtual display ${nameOf(d)}`}
                onClick={() => setClosing([d])}
                data-virtual-row-close
              >
                Close
              </button>
            </div>
          ))}
        </div>
      )}
      {closing && (
        <CloseDisplaysDialog
          names={closing.map(nameOf)}
          kept={closing.filter((d) => d.keepContent).length}
          busy={busy}
          onCancel={() => setClosing(null)}
          onConfirm={() => void act(() => Promise.all(closing.map((d) => closeVirtualDisplay(d.key)))).then(() => setClosing(null))}
        />
      )}
      {error && overview && <p className="text-xs text-[var(--pc-warn)]">{error}</p>}
    </section>
  );
}

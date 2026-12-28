"use client";

import { useEffect, useId, useRef, useState } from "react";
import { useBackCloses } from "@/hooks/use-back-closes";
import { useFocusTrap } from "@/hooks/use-focus-trap";
import { BodyPortal, phoneSheetProps } from "@/components/ui/body-portal";
import { AppPicker } from "@/components/adboard/app-picker";
import { CloseDisplaysDialog } from "@/components/adboard/close-displays-dialog";
import { SwitchRow } from "@/components/ui/switch";
import { devicesClient } from "@/lib/api/client";
import type { Device } from "@/lib/devices/types";
import { useStoredString } from "@/hooks/use-stored-flag";
import {
  DEFAULTS_KEY,
  SIZE_PRESETS,
  isVirtualKey,
  parseDefaults,
  parseDisplayKey,
  presetIdFor,
  serializeDefaults,
  specError,
  validComponent,
  validPackage,
  type VirtualDisplaySpec,
} from "@/lib/devices/virtual-display";
import {
  closeVirtualDisplay,
  createVirtualDisplay,
  keepVirtualDisplay,
  launchOnVirtualDisplay,
  listVirtualDisplays,
  type VirtualDisplayInfo,
} from "@/lib/devices/virtual-display-client";

const FIELD =
  "h-11 min-w-0 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-paper)] px-3 text-sm text-[var(--pc-ink)] outline-none focus-visible:border-[var(--pc-accent)]";

/**
 * Add a virtual display to a phone, or launch an app on / close one.
 * A virtual display is an independent Android screen made by the agent; it
 * appears as one more device once created.
 */
export function VirtualDisplayDialog({ device, onClose }: { device: Device; onClose: () => void }) {
  const virtual = isVirtualKey(device.serial);
  const titleId = useId();
  const [storedDefaults, setStoredDefaults] = useStoredString(DEFAULTS_KEY);
  const [spec, setSpec] = useState<VirtualDisplaySpec>(() => parseDefaults(storedDefaults));
  const [preset, setPreset] = useState(() => presetIdFor(parseDefaults(storedDefaults)));
  const [component, setComponent] = useState("");
  // Asked for each display: nothing opens by itself because an earlier one did.
  const [recreate, setRecreate] = useState(false);
  const [info, setInfo] = useState<VirtualDisplayInfo | null>(null);
  const dialogRef = useRef<HTMLDivElement>(null);
  useFocusTrap(dialogRef);
  useBackCloses(onClose);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState<{ ok: boolean; text: string } | null>(null);
  const [closing, setClosing] = useState(false);

  useEffect(() => {
    // The question on top takes Escape.
    if (closing) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      // Capture phase: close the dialog instead of sending Escape to the phone.
      event.stopPropagation();
      onClose();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [onClose, closing]);

  const phoneId = parseDisplayKey(device.id)?.serial;
  useEffect(() => {
    if (!virtual || !phoneId) return;
    let live = true;
    listVirtualDisplays(phoneId)
      .then(({ displays }) => live && setInfo(displays.find((display) => display.key === device.serial) ?? null))
      // Without it the switch stays away; starting apps and closing still work.
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [virtual, phoneId, device.serial]);

  async function act(work: () => Promise<string | void>) {
    setBusy(true);
    setNote(null);
    try {
      const done = await work();
      if (done) setNote({ ok: true, text: done });
      return true;
    } catch (error) {
      setNote({ ok: false, text: error instanceof Error ? error.message : "Failed" });
      return false;
    } finally {
      setBusy(false);
    }
  }

  const setNumber = (key: "width" | "height" | "dpi") => (event: React.ChangeEvent<HTMLInputElement>) => {
    setPreset("custom");
    setSpec((prev) => ({ ...prev, [key]: Number(event.target.value) }));
  };
  const problem = virtual ? null : specError(spec);
  const app = component.trim();
  const componentProblem =
    app && !validComponent(app) && !validPackage(app) ? "Use a package, for example com.android.settings, or package/.Activity for one screen of it." : null;

  async function startApp() {
    if (validComponent(app)) return launchOnVirtualDisplay(device.serial, app);
    // By package: ADBoard finds the app's own start screen and opens it on this display.
    const [result] = (await devicesClient.runCommand([device], "launch", app)).results;
    if (!result?.ok) throw new Error(result?.error || `${app} could not be started.`);
  }

  return (
    <BodyPortal>
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/40 p-4" data-virtual-display-dialog {...phoneSheetProps()}>
      <div
        ref={dialogRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        className="flex max-h-[calc(100dvh-2rem)] w-full max-w-sm flex-col gap-3 overflow-y-auto rounded-xl border border-[var(--pc-line)] bg-[var(--pc-paper)] p-4 shadow-lg"
      >
        <h3 id={titleId} className="t-heading text-[var(--pc-ink)]">
          {virtual ? "Virtual display" : "Add a virtual display"}
        </h3>
        <p className="text-sm text-[var(--pc-muted)]">
          {virtual
            ? `${device.name} is a separate Android screen on the phone. Apps you start here do not appear on the phone's own screen.`
            : `A second, independent screen on ${device.name}. It runs its own apps and shows up as another phone. Needs Android 13 or newer.`}
        </p>

        {virtual ? (
          <form
            className="flex flex-col gap-3"
            onSubmit={(event) => {
              event.preventDefault();
              if (busy || !app || componentProblem) return;
              void act(async () => {
                await startApp();
                return "Started.";
              });
            }}
          >
            <AppPicker
              device={device}
              label="Start an app on this display"
              value={component}
              onChange={setComponent}
              placeholder="com.android.settings"
              inputProps={{ "data-virtual-component": true }}
            />
            {componentProblem && <p className="text-xs text-[var(--pc-warn)]">{componentProblem}</p>}
            <div className="flex flex-wrap gap-2">
              <button
                className="pc-toggle pc-toggle-md"
                disabled={busy || !app || !!componentProblem}
                type="submit"
                data-virtual-launch
              >
                Start app
              </button>
              <button
                type="button"
                className="pc-toggle pc-toggle-md"
                disabled={busy}
                onClick={() => setClosing(true)}
                data-virtual-close
              >
                Close display
              </button>
            </div>
            {info && (
              <SwitchRow
                className="px-0!"
                label="Open it again after a reconnect"
                description={
                  info.recreate === undefined
                    ? "Not possible yet: the computer this phone is plugged into runs an older ADBoard."
                    : "When the phone comes back or ADBoard restarts. Same size and first app; what else was open on it is gone."
                }
                checked={info.recreate === true}
                disabled={busy || info.recreate === undefined}
                onChange={(event) => {
                  const next = event.target.checked;
                  void act(async () => {
                    await keepVirtualDisplay(device.serial, next);
                    setInfo((prev) => prev && { ...prev, recreate: next });
                  });
                }}
                data-virtual-recreate
              />
            )}
          </form>
        ) : (
          <form
            className="flex flex-col gap-3"
            onSubmit={(event) => {
              event.preventDefault();
              if (busy || problem) return;
              void act(async () => {
                await createVirtualDisplay(device.id, spec, recreate);
                // The next dialog starts from what was just used.
                setStoredDefaults(serializeDefaults(spec));
                onClose();
              });
            }}
          >
            <label className="flex flex-col gap-1 text-sm text-[var(--pc-ink)]">
              Size of the new display
              <select
                className={FIELD}
                value={preset}
                onChange={(event) => {
                  const next = SIZE_PRESETS.find((p) => p.id === event.target.value);
                  setPreset(event.target.value);
                  if (next) setSpec((prev) => ({ ...prev, width: next.width, height: next.height, dpi: next.dpi }));
                }}
                data-virtual-preset
              >
                {SIZE_PRESETS.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.label}
                  </option>
                ))}
                {preset === "custom" && <option value="custom">Custom</option>}
              </select>
            </label>
            <div className="grid grid-cols-3 gap-2">
              {(["width", "height", "dpi"] as const).map((key) => (
                <label key={key} className="flex flex-col gap-1 text-xs text-[var(--pc-muted)]">
                  {key === "dpi" ? "Density (dpi)" : key === "width" ? "Width" : "Height"}
                  <input className={FIELD} type="number" inputMode="numeric" value={spec[key]} onChange={setNumber(key)} data-virtual-field={key} />
                </label>
              ))}
            </div>
            <AppPicker
              device={device}
              label="App to start (optional)"
              value={spec.startApp ?? ""}
              onChange={(startApp) => setSpec((prev) => ({ ...prev, startApp }))}
              placeholder="org.mozilla.firefox"
              inputProps={{ "data-virtual-start-app": true }}
            />
            <div className="flex flex-col gap-1">
              <SwitchRow
                className="px-0!"
                label="Keep its apps when it closes"
                description="They move to the phone's own screen instead of closing."
                checked={spec.keepContent === true}
                onChange={(event) => setSpec((prev) => ({ ...prev, keepContent: event.target.checked }))}
                data-virtual-keep-content
              />
              <SwitchRow
                className="px-0!"
                label="Open it again after a reconnect"
                description="When the phone comes back or ADBoard restarts, with the same size and app."
                checked={recreate}
                onChange={(event) => setRecreate(event.target.checked)}
                data-virtual-recreate
              />
            </div>
            {problem ? (
              <p className="text-xs text-[var(--pc-warn)]">{problem}</p>
            ) : (
              <p className="text-xs text-[var(--pc-muted)]">The phone&apos;s own screen keeps its size.</p>
            )}
            <div className="flex flex-wrap gap-2">
              <button
                className="pc-toggle pc-toggle-md"
                disabled={busy || !!problem}
                type="submit"
                data-virtual-create
              >
                {busy ? "Creating…" : "Create display"}
              </button>
            </div>
          </form>
        )}
        {closing && (
          <CloseDisplaysDialog
            names={[device.name]}
            kept={info?.keepContent ? 1 : 0}
            busy={busy}
            onCancel={() => setClosing(false)}
            onConfirm={() =>
              void act(async () => {
                await closeVirtualDisplay(device.serial);
                onClose();
              }).then((done) => !done && setClosing(false))
            }
          />
        )}
        {note && (
          <p className={note.ok ? "text-xs text-[var(--pc-signal)]" : "text-xs text-[var(--pc-warn)]"} role="status" data-virtual-note>
            {note.text}
          </p>
        )}
        <div className="flex justify-end">
          <button type="button" className="pc-toggle pc-toggle-md" onClick={onClose}>
            {note || virtual ? "Done" : "Cancel"}
          </button>
        </div>
      </div>
    </div>
    </BodyPortal>
  );
}

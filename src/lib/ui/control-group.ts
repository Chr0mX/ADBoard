/**
 * Says when a touch, key or navigation press on the phone stage goes anywhere but to the phone shown, and only
 * there. "All" and "Multi" modes send to a group; the mode is kept by this browser across reloads
 * (`CONTROL_MODE_KEY`), so the stage must show it.
 *
 * Pure module: runs under `node --test`.
 */
export type ControlModeName = "selected" | "multi" | "all";

/** `targets`: the phones input really goes to now. `shownId`: the phone on the stage. */
export function controlGroupLabel(
  mode: ControlModeName | undefined,
  targets: ReadonlyArray<{ id: string; name: string }>,
  shownId?: string | null,
): string | null {
  if (!mode || mode === "selected") return null;
  // Nothing online is said by the stage itself; no ticked phone is not.
  if (targets.length === 0) return mode === "multi" ? "No ticked phone to control" : null;
  const shown = !shownId || targets.some((target) => target.id === shownId);
  if (targets.length === 1) return shown ? null : `Controlling ${targets[0].name}, not the phone shown`;
  const which = mode === "all" ? "all online phones" : "the ticked phones";
  return `Controlling ${targets.length} phones (${which}${shown ? "" : ", not the one shown"})`;
}

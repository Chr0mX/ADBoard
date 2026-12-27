/*
 * The two ways to bring a phone back, named and explained once: for the stage's Device actions, a phone's ⋯ menu, the
 * Devices toolbar, Manage and the agent page. Pure: runs under `node --test`.
 */

export type RecoveryOp = "reconnect" | "restartAdb";

export const RECOVERY: Record<RecoveryOp, { label: string; hint: string; effect: string }> = {
  reconnect: {
    label: "Reconnect video",
    hint: "Restarts the live picture and touch",
    effect: "The live picture and touch stop for a moment, and a macro running there can miss a step.",
  },
  restartAdb: {
    label: "Restart ADB",
    hint: "Drops the phone's ADB link and brings it back",
    effect: "The phone goes offline for a few seconds. Installs, file transfers and macros running there are interrupted.",
  },
};

type Named = { name: string };
const names = (phones: readonly Named[]) => phones.map((phone) => phone.name).join(", ");
const count = (phones: readonly Named[]) => (phones.length === 1 ? phones[0].name : `${phones.length} phones`);

/** What the confirmation says. The Devices toolbar does both at once: online phones get one, offline ones the other. */
export function recoveryCopy({ reconnect = [], restartAdb = [] }: { reconnect?: readonly Named[]; restartAdb?: readonly Named[] }): {
  title: string;
  lines: string[];
  confirmLabel: string;
} {
  if (reconnect.length > 0 && restartAdb.length > 0) {
    return {
      title: `Reconnect ${reconnect.length + restartAdb.length} phones?`,
      lines: [
        `${RECOVERY.reconnect.label}: ${names(reconnect)}. ${RECOVERY.reconnect.effect}`,
        `${RECOVERY.restartAdb.label}, because they are offline: ${names(restartAdb)}.`,
      ],
      confirmLabel: "Reconnect",
    };
  }
  const op: RecoveryOp = restartAdb.length > 0 ? "restartAdb" : "reconnect";
  const phones = op === "restartAdb" ? restartAdb : reconnect;
  return {
    title: `${RECOVERY[op].label} on ${count(phones)}?`,
    lines: [...(phones.length > 1 ? [names(phones)] : []), RECOVERY[op].effect],
    confirmLabel: RECOVERY[op].label,
  };
}

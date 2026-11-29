"use client";

import { useCallback, useEffect, useState } from "react";
import { NO_AGENT, hasAgent } from "@/lib/events/client";
import { getIosDevices, pressIosHome, restartIosPhone } from "@/lib/devices/ios-tools-client";
import { checklist, summary, type IosDevices, type IosPhone } from "@/lib/devices/ios-devices";

const DOT = {
  done: "bg-[var(--pc-signal)]",
  current: "bg-[var(--pc-accent)]",
  problem: "bg-[var(--pc-warn)]",
  pending: "bg-[var(--pc-line)]",
} as const;

const STATE_WORD = { done: "done", current: "in progress", problem: "needs attention", pending: "waiting" } as const;

/**
 * Every iPhone on this computer and how far its WebDriverAgent bring-up has got, with the fix for the step
 * that is stuck. "Test Home" presses Home through WebDriverAgent: the quickest proof that control works.
 */
export function IosPhonesCard() {
  const agent = hasAgent();
  const [data, setData] = useState<IosDevices | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      setData(await getIosDevices());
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
    }, 2000);
    return () => {
      clearTimeout(first);
      clearInterval(timer);
    };
  }, [agent, load]);

  return (
    <div className="flex flex-col gap-3" data-ios-phones>
      {!agent && <p className="text-xs text-[var(--pc-muted)]">{NO_AGENT}.</p>}
      {agent && !data && <p className="text-xs text-[var(--pc-muted)]">{error ?? "Looking for iPhones…"}</p>}
      {agent && data && error && <p className="text-xs text-[var(--pc-warn)]">{error}</p>}
      {data?.idleReason && (
        <p className="text-xs text-[var(--pc-warn)]" data-ios-idle>
          Not looking for iPhones: {data.idleReason}
        </p>
      )}
      {data && data.phones.length === 0 && !data.idleReason && (
        <p className="text-xs text-[var(--pc-muted)]">No iPhone found. Connect one with a USB cable and unlock it.</p>
      )}
      {data?.phones.map((phone) => <PhoneRow key={phone.serial} phone={phone} onChanged={load} />)}
    </div>
  );
}

function PhoneRow({ phone, onChanged }: { phone: IosPhone; onChanged: () => Promise<void> }) {
  const [note, setNote] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const rows = checklist(phone);

  async function act(work: () => Promise<void>, done: string) {
    setBusy(true);
    try {
      await work();
      setNote(done);
      await onChanged();
    } catch (e) {
      setNote(e instanceof Error ? e.message : "Failed");
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="flex flex-col gap-2 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)] p-4" data-ios-phone={phone.id} data-ios-step={phone.step}>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span className="flex min-w-0 flex-col">
          <h4 className="t-heading truncate text-[var(--pc-ink)]">{phone.name}</h4>
          <span className="text-meta text-[var(--pc-muted)]">iOS {phone.iosVersion || "unknown"} · {summary(phone)}</span>
        </span>
        <span className="flex gap-2">
          <button type="button" className="pc-toggle pc-toggle-sm" disabled={busy || phone.step !== "ready"} onClick={() => void act(() => pressIosHome(phone.id), "Home sent")} data-ios-home>
            Test Home
          </button>
          <button type="button" className="pc-toggle pc-toggle-sm" disabled={busy || !phone.trusted} onClick={() => void act(() => restartIosPhone(phone.id), "Starting again")} data-ios-restart>
            Restart
          </button>
        </span>
      </div>
      <ol className="flex flex-col gap-1">
        {rows.map((row) => (
          <li key={row.id} className="flex items-center gap-2 text-sm text-[var(--pc-ink)]" data-ios-row={row.id} data-state={row.state}>
            <span className={`inline-block size-2 shrink-0 rounded-full ${DOT[row.state]}`} aria-hidden />
            {row.label}
            <span className="sr-only">{STATE_WORD[row.state]}</span>
          </li>
        ))}
      </ol>
      <p className={`break-words text-meta ${phone.blocked || phone.step === "failed" ? "text-[var(--pc-warn)]" : "text-[var(--pc-muted)]"}`} role={phone.blocked ? "alert" : "status"} data-ios-message>
        {phone.message}
      </p>
      {note && <p className="text-meta text-[var(--pc-muted)]" role="status">{note}</p>}
    </section>
  );
}

"use client";

import { useEffect, useState, type FormEvent } from "react";
import { cn } from "@/lib/utils";
import {
  disableTwoStep,
  enableTwoStep,
  fetchTwoStep,
  renewRecoveryCodes,
  startTwoStepSetup,
  type TwoStepSetup,
  type TwoStepStatus,
} from "@/lib/api/auth";
import { groupSecret, recoveryCodesFile } from "@/lib/access/two-step";
import { copyText } from "@/lib/ui/copy-text";

type Step =
  | { kind: "idle" }
  /** The password is asked again before anything changes. */
  | { kind: "password"; to: "setup" | "disable" | "codes" }
  | { kind: "scan"; setup: TwoStepSetup }
  | { kind: "codes"; codes: string[] };

const NEXT: Record<"setup" | "disable" | "codes", { button: string; note: string }> = {
  setup: { button: "Continue", note: "Enter your password to set it up." },
  disable: { button: "Turn off", note: "Enter your password to turn it off. After that, your password alone signs you in, and your recovery codes stop working." },
  codes: { button: "Make new codes", note: "Enter your password to make new recovery codes. The old ones stop working." },
};

/** A code from an authenticator app after the password: status, set-up, recovery codes, turning it off. */
export function TwoStepSection({ fieldClass }: { fieldClass: string }) {
  const [status, setStatus] = useState<TwoStepStatus | null>(null);
  const [unsupported, setUnsupported] = useState(false);
  const [tick, setTick] = useState(0);
  const [step, setStep] = useState<Step>({ kind: "idle" });
  const [password, setPassword] = useState("");
  const [code, setCode] = useState("");
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<{ text: string; bad: boolean } | null>(null);

  useEffect(() => {
    let cancelled = false;
    fetchTwoStep()
      .then((next) => {
        if (cancelled) return;
        if (next) setStatus(next);
        else setUnsupported(true);
      })
      .catch((error: unknown) => {
        if (!cancelled) setMessage({ text: error instanceof Error ? error.message : "Could not load two-step sign-in.", bad: true });
      });
    return () => {
      cancelled = true;
    };
  }, [tick]);

  if (unsupported) return null;

  const go = (next: Step) => {
    setStep(next);
    setPassword("");
    setCode("");
    setMessage(null);
  };

  const run = (event: FormEvent, work: () => Promise<void>) => {
    event.preventDefault();
    if (busy) return;
    setBusy(true);
    setMessage(null);
    work()
      .then(() => setTick((n) => n + 1))
      .catch((error: unknown) => setMessage({ text: error instanceof Error ? error.message : "That did not work.", bad: true }))
      .finally(() => setBusy(false));
  };

  const proven = (event: FormEvent, to: "setup" | "disable" | "codes") =>
    run(event, async () => {
      if (to === "setup") go({ kind: "scan", setup: await startTwoStepSetup(password) });
      else if (to === "codes") go({ kind: "codes", codes: await renewRecoveryCodes(password) });
      else {
        await disableTwoStep(password);
        go({ kind: "idle" });
        setMessage({ text: "Two-step sign-in is off.", bad: false });
      }
    });

  return (
    <section className="flex flex-col gap-2" aria-labelledby="adboard-two-step-title" data-two-step={status ? (status.enabled ? "on" : "off") : "loading"}>
      <h4 id="adboard-two-step-title" className="text-sm font-medium text-[var(--pc-ink)]">
        Two-step sign-in
      </h4>
      <p className="text-xs text-[var(--pc-muted)]">
        Your password, then a code from an authenticator app on your phone. It works on any address, also over plain http. A passkey signs you in without a code.
      </p>

      {status?.enabled && step.kind === "idle" && (
        <>
          {status.damaged ? (
            <p role="alert" className="text-sm text-[var(--pc-warn)]">
              ADBoard lost the data your codes are checked with. Turn two-step sign-in off and set it up again before you sign out.
            </p>
          ) : (
            <p className="text-sm text-[var(--pc-ink)]">
              On since {when(status.since)}.{" "}
              <span className={status.recoveryCodesLeft < 3 ? "text-[var(--pc-warn)]" : "text-[var(--pc-muted)]"} data-codes-left>
                {status.recoveryCodesLeft === 0 ? "No recovery codes left: make new ones." : `${status.recoveryCodesLeft} recovery code${status.recoveryCodesLeft === 1 ? "" : "s"} left.`}
              </span>
            </p>
          )}
          <div className="flex flex-wrap gap-2">
            {!status.damaged && (
              <button type="button" className="pc-toggle pc-toggle-md" onClick={() => go({ kind: "password", to: "codes" })}>
                New recovery codes
              </button>
            )}
            <button type="button" className="pc-toggle pc-toggle-md" onClick={() => go({ kind: "password", to: "disable" })}>
              Turn off two-step sign-in
            </button>
          </div>
        </>
      )}
      {status && !status.enabled && step.kind === "idle" && (
        <div>
          <button type="button" className="pc-toggle pc-toggle-md" onClick={() => go({ kind: "password", to: "setup" })}>
            Set up two-step sign-in
          </button>
        </div>
      )}

      {step.kind === "password" && (
        <form className="flex flex-col gap-2" data-two-step-password onSubmit={(event) => proven(event, step.to)}>
          <label htmlFor="adboard-two-step-password" className="text-sm text-[var(--pc-muted)]">
            {NEXT[step.to].note}
          </label>
          <span className="flex min-w-0 flex-wrap items-center gap-2">
            <input
              id="adboard-two-step-password"
              type="password"
              autoComplete="current-password"
              autoFocus
              value={password}
              onChange={(event) => setPassword(event.target.value)}
              className={cn(fieldClass, "min-w-0 flex-1")}
            />
            <button type="submit" className="pc-toggle pc-toggle-md" disabled={busy || !password}>
              {busy ? "Checking…" : NEXT[step.to].button}
            </button>
            <button type="button" className="pc-toggle pc-toggle-md" onClick={() => go({ kind: "idle" })}>
              Cancel
            </button>
          </span>
        </form>
      )}

      {step.kind === "scan" && (
        <form
          className="flex flex-col gap-3"
          data-two-step-scan
          onSubmit={(event) => run(event, async () => go({ kind: "codes", codes: await enableTwoStep(step.setup.setupId, code) }))}
        >
          <p className="text-sm text-[var(--pc-ink)]">Scan this with your authenticator app, then type the code it shows.</p>
          {/* eslint-disable-next-line @next/next/no-img-element -- an inline SVG: nothing to load or resize */}
          <img
            alt="QR code for your authenticator app"
            src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(step.setup.svg)}`}
            className="h-auto w-[220px] self-center rounded-lg bg-white p-2"
          />
          <p className="text-xs leading-relaxed text-[var(--pc-muted)]">
            On this same phone,{" "}
            <a href={step.setup.uri} className="text-[var(--pc-accent)] underline underline-offset-2">
              open it in the app
            </a>
            . Or type this key into the app:{" "}
            <code className="font-mono text-[var(--pc-ink)] select-all [overflow-wrap:anywhere]" data-two-step-key>
              {groupSecret(step.setup.secret)}
            </code>
          </p>
          <span className="flex min-w-0 flex-wrap items-center gap-2">
            <input
              aria-label="Code from the app"
              placeholder="6-digit code"
              inputMode="numeric"
              autoComplete="one-time-code"
              autoFocus
              value={code}
              onChange={(event) => setCode(event.target.value)}
              className={cn(fieldClass, "min-w-0 flex-1 font-mono")}
            />
            <button type="submit" className="pc-toggle pc-toggle-md" disabled={busy || code.replace(/\s/g, "").length !== 6}>
              {busy ? "Checking…" : "Turn on"}
            </button>
            <button type="button" className="pc-toggle pc-toggle-md" onClick={() => go({ kind: "idle" })}>
              Cancel
            </button>
          </span>
        </form>
      )}

      {step.kind === "codes" && <RecoveryCodes codes={step.codes} onDone={() => go({ kind: "idle" })} />}

      {message && (
        <p role={message.bad ? "alert" : "status"} className={cn("text-sm", message.bad ? "text-[var(--pc-warn)]" : "text-[var(--pc-signal)]")}>
          {message.text}
        </p>
      )}
    </section>
  );
}

function when(text: string | null): string {
  const date = text ? new Date(text) : null;
  return date && !Number.isNaN(date.getTime()) ? date.toLocaleDateString(undefined, { dateStyle: "medium" }) : "an unknown day";
}

function RecoveryCodes({ codes, onDone }: { codes: string[]; onDone: () => void }) {
  const [kept, setKept] = useState(false);
  const [note, setNote] = useState<string | null>(null);
  const download = () => {
    const url = URL.createObjectURL(new Blob([recoveryCodesFile(window.location.host, codes)], { type: "text/plain" }));
    const link = Object.assign(document.createElement("a"), { href: url, download: "adboard-recovery-codes.txt" });
    link.click();
    URL.revokeObjectURL(url);
  };
  return (
    <div className="flex flex-col gap-3" data-recovery-codes>
      <p className="text-sm text-[var(--pc-ink)]">
        Two-step sign-in is on. Keep these recovery codes somewhere other than your phone: each one signs you in once if the phone is lost. They are not shown again.
      </p>
      <ul className="grid grid-cols-1 gap-x-4 gap-y-1 font-mono text-sm text-[var(--pc-ink)] min-[420px]:grid-cols-2">
        {codes.map((code) => (
          <li key={code} className="select-all">
            {code}
          </li>
        ))}
      </ul>
      <div className="flex flex-wrap items-center gap-2">
        <button
          type="button"
          className="pc-toggle pc-toggle-md"
          onClick={() =>
            void copyText(codes.join("\n"))
              .then(() => setNote("Copied."))
              .catch(() => setNote("This browser did not allow copying. Download them, or write them down."))
          }
        >
          Copy codes
        </button>
        <button type="button" className="pc-toggle pc-toggle-md" onClick={download}>
          Download codes
        </button>
        {note && (
          <span role="status" className="text-xs text-[var(--pc-muted)]">
            {note}
          </span>
        )}
      </div>
      <label className="pc-choice-row">
        <input type="checkbox" className="pc-checkbox" checked={kept} onChange={(event) => setKept(event.target.checked)} />
        <span className="min-w-0 flex-1">I have saved these codes</span>
      </label>
      <div>
        <button type="button" className="pc-toggle pc-toggle-md" disabled={!kept} onClick={onDone}>
          Done
        </button>
      </div>
    </div>
  );
}

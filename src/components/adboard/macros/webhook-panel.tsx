"use client";

import { useState } from "react";
import { Copy, KeyRound } from "lucide-react";
import { ConfirmDialog } from "@/components/adboard/desk/bits";
import { addressOf } from "@/lib/macro/hooks";
import { webhookCurl } from "@/lib/macro/schedules-view";
import { copyText } from "@/lib/ui/copy-text";

/** Text to copy, with the button that does it. Selected on focus, for browsers that refuse to copy. */
function CopyLine({ label, text, long = false, attr }: { label: string; text: string; long?: boolean; attr: string }) {
  const [state, setState] = useState<"idle" | "done" | "failed">("idle");
  const field = "min-w-0 flex-1 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)] px-3 font-mono text-xs text-[var(--pc-ink)]";
  return (
    <div className="flex flex-col gap-1" {...{ [attr]: "" }}>
      <span className="text-sm font-medium text-[var(--pc-ink)]">{label}</span>
      <div className="flex items-start gap-2">
        {long ? (
          <textarea readOnly rows={4} aria-label={label} value={text} onFocus={(event) => event.target.select()} className={`${field} resize-none py-2 break-all`} />
        ) : (
          <input readOnly aria-label={label} value={text} autoComplete="off" onFocus={(event) => event.target.select()} className={`${field} h-11`} />
        )}
        <button type="button" className="pc-toggle pc-toggle-md" aria-label={`Copy: ${label}`} onClick={() => void copyText(text).then(() => setState("done"), () => setState("failed"))}>
          <Copy className="size-4" aria-hidden /> {state === "done" ? "Copied" : "Copy"}
        </button>
      </div>
      {state === "failed" && <span className="text-xs text-[var(--pc-warn)]">Could not copy. Select the text instead.</span>}
    </div>
  );
}

/**
 * A webhook schedule's address, and its key the one time it is known. The key lives in the parent's state only while
 * this is open: closing drops it, and ADBoard itself keeps just a hash.
 */
export function WebhookPanel({
  scheduleId,
  name,
  hasKey,
  fresh,
  busy,
  error,
  onNewKey,
  onClose,
}: {
  scheduleId: string;
  name: string;
  /** Null while not known. */
  hasKey: boolean | null;
  fresh: { address: string; key: string } | null;
  busy: boolean;
  error: string | null;
  onNewKey: () => void;
  onClose: () => void;
}) {
  const [confirming, setConfirming] = useState(false);
  const address = fresh?.address ?? addressOf(scheduleId);
  return (
    <div className="flex flex-col gap-4 pb-4" data-webhook-panel={scheduleId}>
      <p className="text-sm text-[var(--pc-muted)]">A POST request to this address starts “{name}”. Whoever has the key can do that, and nothing else.</p>
      {!fresh && (
        <p className="text-sm text-[var(--pc-ink)]" data-webhook-status>
          {busy ? "Making a key…" : hasKey === null ? "Checking for a key…" : hasKey ? "It has a key. A key is shown only once, so if yours is lost, make a new one." : "It has no key yet, so nobody can call it."}
        </p>
      )}
      <CopyLine label="Address" text={address} attr="data-webhook-address" />
      {fresh && (
        <div className="flex flex-col gap-4 rounded-xl border border-[var(--pc-accent)] p-3" data-webhook-reveal>
          <p role="status" className="text-sm font-medium text-[var(--pc-ink)]">
            Copy the key now. It is not shown again after you close this.
          </p>
          <CopyLine label="Key" text={fresh.key} attr="data-webhook-key" />
          <CopyLine label="Try it" text={webhookCurl(fresh.address, fresh.key)} long attr="data-webhook-curl" />
          <p className="text-xs text-[var(--pc-muted)]" data-webhook-query-note>
            A program that cannot send headers may add <code className="font-mono">?key=</code> and the key to the address instead. The key then ends up in the logs of every reverse proxy on the way, so use the header when you can.
          </p>
        </div>
      )}
      {error && (
        <p role="alert" className="text-sm text-[var(--pc-warn)]">
          No key was made: {error}
        </p>
      )}
      <div className="flex flex-wrap justify-end gap-2">
        {!fresh && (
          <button type="button" className="pc-toggle pc-toggle-md" disabled={busy} onClick={() => (hasKey === false ? onNewKey() : setConfirming(true))} data-webhook-new>
            <KeyRound className="size-4" aria-hidden /> {hasKey === false ? "Make a key" : "New key"}
          </button>
        )}
        <button type="button" className="h-11 min-h-11 rounded-xl bg-[var(--pc-accent-fill)] px-4 text-sm font-semibold text-white" onClick={onClose} data-webhook-done>
          {fresh ? "I have copied it" : "Close"}
        </button>
      </div>
      {confirming && (
        <ConfirmDialog
          title="Make a new key?"
          body={`The old key of “${name}” stops working at once. Every program that uses it needs the new one.`}
          confirmLabel="Make new key"
          onCancel={() => setConfirming(false)}
          onConfirm={() => {
            setConfirming(false);
            onNewKey();
          }}
        />
      )}
    </div>
  );
}

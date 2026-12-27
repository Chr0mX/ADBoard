"use client";

import { useEffect, useState, type FormEvent } from "react";
import { KeyRound } from "lucide-react";
import { cn } from "@/lib/utils";
import {
  fetchAuthLog,
  listPasskeys,
  registerPasskey,
  removePasskey,
  renamePasskey,
  revokeOtherSessions,
  type AuthLogEntry,
  type PasskeyInfo,
} from "@/lib/api/auth";
import { passkeyError, passkeyUnavailableReason } from "@/lib/api/passkeys";
import { usePasskeysSupported } from "@/hooks/use-passkeys-supported";
import { ConfirmDialog } from "@/components/adboard/desk/bits";
import { TwoStepSection } from "@/components/adboard/desk/two-step-section";
import { useAgentSessionInfo } from "@/components/adboard/sign-in-gate";

const fieldClass =
  "h-11 min-h-11 min-w-0 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-paper)] px-3 text-sm text-[var(--pc-ink)] outline-none focus-visible:border-[var(--pc-accent)] pointer-fine:h-9 pointer-fine:min-h-9";

function when(text: string | null | undefined): string {
  if (!text) return "never";
  const date = new Date(text);
  return Number.isNaN(date.getTime()) ? text : date.toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
}

/** Passkeys, two-step sign-in and other signed-in browsers. The password itself is in the Account block. */
export function SecurityBody() {
  const session = useAgentSessionInfo();
  const [tick, setTick] = useState(0);
  const [data, setData] = useState<{ tick: number; passkeys: PasskeyInfo[]; max: number; sessions: number } | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<{ text: string; bad: boolean } | null>(null);
  const [editing, setEditing] = useState<{ id: string; name: string } | null>(null);
  const [removing, setRemoving] = useState<PasskeyInfo | null>(null);
  const supported = usePasskeysSupported();

  useEffect(() => {
    let cancelled = false;
    listPasskeys()
      .then((result) => {
        if (cancelled) return;
        setData({ tick, ...result });
        setLoadError(null);
      })
      .catch((error: unknown) => {
        if (!cancelled) setLoadError(error instanceof Error ? error.message : "Could not load passkeys.");
      });
    return () => {
      cancelled = true;
    };
  }, [tick]);

  const run = async (work: () => Promise<string>) => {
    setBusy(true);
    setMessage(null);
    try {
      setMessage({ text: await work(), bad: false });
      setTick((n) => n + 1);
    } catch (error) {
      setMessage({ text: passkeyError(error).message, bad: true });
    } finally {
      setBusy(false);
    }
  };

  const add = (event: FormEvent) => {
    event.preventDefault();
    const label = name.trim() || "This device";
    void run(async () => {
      await registerPasskey(label);
      setName("");
      return `Passkey "${label}" added.`;
    });
  };

  const unavailable = !supported ? passkeyUnavailableReason() : null;
  const passkeys = data?.passkeys ?? [];

  return (
    <div className="flex flex-col gap-4" data-security>
      <section className="flex flex-col gap-2" aria-labelledby="adboard-passkeys-title">
        <h4 id="adboard-passkeys-title" className="text-sm font-medium text-[var(--pc-ink)]">
          Passkeys
        </h4>
        <p className="text-xs text-[var(--pc-muted)]">
          Sign in with your fingerprint, face or a security key. Your password keeps working, so a lost device never locks you out.
        </p>
        {unavailable && <p className="text-xs text-[var(--pc-warn)]" data-passkey-unavailable>{unavailable}</p>}
        {loadError && <p role="alert" className="text-xs text-[var(--pc-warn)]">{loadError}</p>}
        {data && passkeys.length === 0 && <p className="text-xs text-[var(--pc-muted)]">No passkeys yet.</p>}
        <ul className="flex flex-col divide-y divide-[var(--pc-line)]" data-passkey-list>
          {passkeys.map((passkey) => (
            <li key={passkey.id} className="flex min-w-0 flex-wrap items-center gap-2 py-2">
              <KeyRound className="size-4 shrink-0 text-[var(--pc-muted)]" aria-hidden />
              {editing?.id === passkey.id ? (
                <form
                  className="flex min-w-0 flex-1 items-center gap-2"
                  onSubmit={(event) => {
                    event.preventDefault();
                    const next = editing.name.trim();
                    if (!next) return;
                    setEditing(null);
                    void run(async () => {
                      await renamePasskey(passkey.id, next);
                      return "Passkey renamed.";
                    });
                  }}
                >
                  <input
                    autoFocus
                    aria-label="Passkey name"
                    value={editing.name}
                    maxLength={64}
                    onChange={(event) => setEditing({ id: passkey.id, name: event.target.value })}
                    className={cn(fieldClass, "min-w-0 flex-1")}
                  />
                  <button type="submit" className="pc-toggle pc-toggle-sm" disabled={busy}>
                    Save
                  </button>
                  <button type="button" className="pc-toggle pc-toggle-sm" onClick={() => setEditing(null)}>
                    Cancel
                  </button>
                </form>
              ) : (
                <>
                  <span className="min-w-0 flex-1">
                    <span className="block truncate text-sm text-[var(--pc-ink)]">{passkey.name}</span>
                    <span className="block text-meta text-[var(--pc-muted)]">
                      Added {when(passkey.created)} · Last used {when(passkey.lastUsed)}
                    </span>
                  </span>
                  <button type="button" className="pc-toggle pc-toggle-sm" disabled={busy} onClick={() => setEditing({ id: passkey.id, name: passkey.name })} aria-label={`Rename ${passkey.name}`}>
                    Rename
                  </button>
                  <button type="button" className="pc-toggle pc-toggle-sm" disabled={busy} onClick={() => setRemoving(passkey)} aria-label={`Remove ${passkey.name}`}>
                    Remove
                  </button>
                </>
              )}
            </li>
          ))}
        </ul>
        <form onSubmit={add} className="flex min-w-0 flex-wrap items-center gap-2">
          <input
            aria-label="Name for the new passkey"
            placeholder="Name, e.g. Work laptop"
            value={name}
            maxLength={64}
            onChange={(event) => setName(event.target.value)}
            className={cn(fieldClass, "min-w-0 flex-1")}
          />
          <button type="submit" className="pc-toggle pc-toggle-md" disabled={busy || !supported || (data ? passkeys.length >= data.max : false)}>
            {busy ? "Waiting…" : "Add a passkey"}
          </button>
        </form>
      </section>

      <TwoStepSection fieldClass={fieldClass} />

      <section className="flex flex-col gap-2" aria-labelledby="adboard-sessions-title">
        <h4 id="adboard-sessions-title" className="text-sm font-medium text-[var(--pc-ink)]">
          Signed-in browsers
        </h4>
        <p className="text-xs text-[var(--pc-muted)]">
          {data ? `${data.sessions} browser${data.sessions === 1 ? " is" : "s are"} signed in.` : "…"}
          {session.viaBypass ? " This visit is from the ADBoard computer itself and needs no sign-in." : ""}
        </p>
        <div>
          <button
            type="button"
            className="pc-toggle pc-toggle-md"
            disabled={busy}
            onClick={() =>
              void run(async () => {
                const count = await revokeOtherSessions();
                return count === 0 ? "No other browsers were signed in." : `Signed out ${count} other browser${count === 1 ? "" : "s"}.`;
              })
            }
          >
            Sign out other browsers
          </button>
        </div>
      </section>

      {message && (
        <p role={message.bad ? "alert" : "status"} className={cn("text-sm", message.bad ? "text-[var(--pc-warn)]" : "text-[var(--pc-signal)]")}>
          {message.text}
        </p>
      )}
      {removing && (
        <ConfirmDialog
          title="Remove this passkey?"
          body={`"${removing.name}" will no longer sign in to ADBoard. You can add it again later.`}
          confirmLabel="Remove"
          busy={busy}
          onCancel={() => setRemoving(null)}
          onConfirm={() => {
            const target = removing;
            setRemoving(null);
            void run(async () => {
              await removePasskey(target.id);
              return `Passkey "${target.name}" removed.`;
            });
          }}
        />
      )}
    </div>
  );
}

const EVENT_LABELS: Record<string, string> = {
  login_success: "Signed in",
  login_failed: "Sign-in failed",
  logout: "Signed out",
  passkey_registered: "Passkey added",
  passkey_removed: "Passkey removed",
  passkey_login_success: "Passkey sign-in",
  passkey_login_failed: "Passkey failed",
  password_changed: "Password changed",
  code_asked: "Code asked for",
  code_failed: "Code failed",
  recovery_code_used: "Recovery code used",
  recovery_codes_renewed: "New recovery codes",
  two_step_enabled: "Two-step sign-in on",
  two_step_disabled: "Two-step sign-in off",
  two_step_reset: "Two-step sign-in reset",
  rate_limited: "Blocked (too many tries)",
  localhost_bypass: "Local visit",
  settings_changed: "Settings changed",
};

function tone(event: string): string {
  if (event.endsWith("_success") || event === "passkey_registered") return "text-[var(--pc-signal)]";
  if (event.endsWith("_failed") || event === "rate_limited") return "text-[var(--pc-warn)]";
  return "text-[var(--pc-ink)]";
}

const PAGE_SIZE = 25;

/** Who signed in, how and from where. Filters apply when you press Filter; pages hold 25 entries. */
export function AuthLogBody() {
  const [filters, setFilters] = useState({ event: "", user: "", ip: "" });
  const [applied, setApplied] = useState(filters);
  const [page, setPage] = useState(1);
  const [tick, setTick] = useState(0);
  const key = JSON.stringify([applied, page, tick]);
  const [result, setResult] = useState<{ key: string; error?: string; events?: string[]; entries?: AuthLogEntry[]; total?: number } | null>(null);

  useEffect(() => {
    let cancelled = false;
    fetchAuthLog({ ...applied, page, size: PAGE_SIZE })
      .then((response) => {
        if (!cancelled) setResult({ key, events: response.events, entries: response.page.entries, total: response.page.total });
      })
      .catch((error: unknown) => {
        if (!cancelled) setResult({ key, error: error instanceof Error ? error.message : "Could not load the log." });
      });
    return () => {
      cancelled = true;
    };
  }, [applied, page, tick, key]);

  const loading = result?.key !== key;
  const total = result?.total ?? 0;
  const pages = Math.max(1, Math.ceil(total / PAGE_SIZE));

  return (
    <div className="flex flex-col gap-3" data-auth-log>
      <form
        className="flex min-w-0 flex-wrap items-center gap-2"
        onSubmit={(event) => {
          event.preventDefault();
          setApplied(filters);
          setPage(1);
        }}
      >
        <select aria-label="Event" value={filters.event} onChange={(e) => setFilters({ ...filters, event: e.target.value })} className={cn(fieldClass, "px-2")}>
          <option value="">All events</option>
          {(result?.events ?? Object.keys(EVENT_LABELS)).map((event) => (
            <option key={event} value={event}>
              {EVENT_LABELS[event] ?? event}
            </option>
          ))}
        </select>
        <input aria-label="Username" placeholder="Username" value={filters.user} onChange={(e) => setFilters({ ...filters, user: e.target.value })} className={cn(fieldClass, "w-32")} />
        <input aria-label="IP address" placeholder="IP address" value={filters.ip} onChange={(e) => setFilters({ ...filters, ip: e.target.value })} className={cn(fieldClass, "w-36")} />
        <button type="submit" className="pc-toggle pc-toggle-md">
          Filter
        </button>
        <button type="button" className="pc-toggle pc-toggle-md" onClick={() => setTick((n) => n + 1)}>
          Refresh
        </button>
      </form>
      {result?.error && <p role="alert" className="text-sm text-[var(--pc-warn)]">{result.error}</p>}
      {!result?.error && !loading && (result?.entries?.length ?? 0) === 0 && <p className="text-sm text-[var(--pc-muted)]">Nothing logged yet.</p>}
      <ul className={cn("flex flex-col divide-y divide-[var(--pc-line)]", loading && "opacity-60")} aria-busy={loading} data-auth-log-list>
        {(result?.entries ?? []).map((entry, index) => {
          const viaProxy = entry.socket_ip !== entry.client_ip;
          return (
            <li key={`${entry.ts}-${index}`} className="flex min-w-0 flex-col gap-0.5 py-2 text-sm" data-auth-log-row>
              <span className="flex min-w-0 flex-wrap items-baseline gap-x-2">
                <span className={cn("font-medium", tone(entry.event))}>{EVENT_LABELS[entry.event] ?? entry.event}</span>
                <span className="text-[var(--pc-ink)]">{entry.username || "—"}</span>
                <span className="text-meta text-[var(--pc-muted)]">{entry.method}</span>
                <time dateTime={entry.ts} className="ml-auto text-meta text-[var(--pc-muted)]">
                  {when(entry.ts)}
                </time>
              </span>
              <span className="min-w-0 break-words font-mono text-meta text-[var(--pc-muted)]">
                {entry.client_ip}
                {viaProxy && ` · via ${entry.socket_ip}`}
                {entry.forwarded && !entry.proxy_trusted && ` · untrusted header ${entry.forwarded}`}
                {entry.reason && ` · ${entry.reason}`}
              </span>
              {entry.user_agent && <span className="truncate text-meta text-[var(--pc-muted)] [@media(hover:none)]:whitespace-normal [@media(hover:none)]:break-words" title={entry.user_agent}>{entry.user_agent}</span>}
            </li>
          );
        })}
      </ul>
      <div className="flex items-center gap-2 text-xs text-[var(--pc-muted)]">
        <button type="button" className="pc-toggle pc-toggle-sm" disabled={page <= 1 || loading} onClick={() => setPage((p) => Math.max(1, p - 1))}>
          Newer
        </button>
        <span>
          Page {Math.min(page, pages)} of {pages} · {total} entr{total === 1 ? "y" : "ies"}
        </span>
        <button type="button" className="pc-toggle pc-toggle-sm" disabled={page >= pages || loading} onClick={() => setPage((p) => p + 1)}>
          Older
        </button>
      </div>
    </div>
  );
}

"use client";

import { useEffect, useId, useState, type ReactNode } from "react";
import { cn } from "@/lib/utils";
import { fetchAccessSettings, saveAccessSettings, type AccountCallError } from "@/lib/api/auth";
import {
  BYPASS_LABELS,
  changedFields,
  joinTrust,
  parsePublicOrigin,
  riskyChanges,
  sourceLabel,
  splitTrust,
  validateAccess,
  type AccessState,
  type AccessValues,
  type BypassMode,
  type FieldErrors,
  type FieldKey,
  type SourceInfo,
  type TrustMode,
} from "@/lib/desk/access-settings-core";
import { ConfirmDialog } from "@/components/adboard/desk/bits";

export const fieldClass =
  "h-11 min-h-11 min-w-0 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-paper)] px-3 text-sm text-[var(--pc-ink)] outline-none focus-visible:border-[var(--pc-accent)] disabled:cursor-not-allowed disabled:opacity-60 pointer-fine:h-9 pointer-fine:min-h-9";

export function Row({ label, help, source, error, htmlFor, children }: { label: string; help?: ReactNode; source: SourceInfo; error?: string; htmlFor: string; children: ReactNode }) {
  return (
    <div className="flex min-w-0 flex-col gap-1.5">
      <label htmlFor={htmlFor} className="text-sm font-medium text-[var(--pc-ink)]">
        {label}
      </label>
      {children}
      {source.kind === "env" && (
        <p className="text-xs text-[var(--pc-warn)]" data-locked>
          {sourceLabel(source)}. Change it there, not here.
        </p>
      )}
      {error && <p role="alert" className="text-xs text-[var(--pc-warn)]">{error}</p>}
      {help && <p className="text-xs text-[var(--pc-muted)]">{help}</p>}
    </div>
  );
}

/** The skip-sign-in switch and the reverse-proxy address, saved on the ADBoard computer and applied at once. */
export function AccessBody() {
  const [version, setVersion] = useState(0);
  const [loaded, setLoaded] = useState<{ data?: AccessState; error?: string } | null>(null);
  const [notice, setNotice] = useState<string[] | null>(null);

  useEffect(() => {
    let cancelled = false;
    fetchAccessSettings()
      .then((data) => {
        if (!cancelled) setLoaded({ data });
      })
      .catch((error: unknown) => {
        if (!cancelled) setLoaded({ error: error instanceof Error ? error.message : "Could not load the settings." });
      });
    return () => {
      cancelled = true;
    };
    // Only the first load; later states come back from Save.
  }, []);

  if (!loaded) return <p className="text-xs text-[var(--pc-muted)]">Loading…</p>;
  if (!loaded.data) return <p role="alert" className="text-sm text-[var(--pc-warn)]">{loaded.error}</p>;
  return (
    <div className="flex flex-col gap-3" data-access-settings>
      {notice && (
        <div role="status" className="rounded-xl border border-[var(--pc-line)] p-3 text-sm text-[var(--pc-signal)]" data-access-saved>
          {notice.length === 0 ? "Nothing changed." : "Saved and applied. No restart needed."}
          {notice.length > 0 && (
            <ul className="mt-1 list-disc pl-5 text-xs text-[var(--pc-muted)]">
              {notice.map((line) => (
                <li key={line} className="break-words">
                  {line}
                </li>
              ))}
            </ul>
          )}
        </div>
      )}
      <AccessForm
        key={version}
        state={loaded.data}
        onSaved={(next) => {
          setNotice(next.changed ?? []);
          setLoaded({ data: next });
          setVersion((n) => n + 1);
        }}
      />
    </div>
  );
}

function AccessForm({ state, onSaved }: { state: AccessState; onSaved: (next: AccessState) => void }) {
  const id = useId();
  const locked: Record<FieldKey, boolean> = {
    publicOrigin: state.sources.publicOrigin.kind === "env",
    trustProxy: state.sources.trustProxy.kind === "env",
    rpId: state.sources.rpId.kind === "env",
    bypassLocalhost: state.sources.bypassLocalhost.kind === "env",
  };
  const start: AccessValues = {
    publicOrigin: locked.publicOrigin ? state.effective.publicOrigin : state.saved.publicOrigin,
    trustProxy: locked.trustProxy ? state.effective.trustProxy : state.saved.trustProxy,
    rpId: locked.rpId ? state.effective.rpId : state.saved.rpId,
    bypassLocalhost: locked.bypassLocalhost ? state.effective.bypassMode : state.saved.bypassLocalhost,
  };
  const [draft, setDraft] = useState<AccessValues>(start);
  const [trustMode, setTrustMode] = useState<TrustMode>(splitTrust(start.trustProxy).mode);
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [serverErrors, setServerErrors] = useState<FieldErrors>({});
  const [confirm, setConfirm] = useState<{ bypassOn: boolean; passkeys: boolean } | null>(null);

  const set = (patch: Partial<AccessValues>) => {
    setDraft((d) => ({ ...d, ...patch }));
    setServerErrors({});
    setError(null);
  };
  const setTrust = (mode: TrustMode, value: string) => {
    setTrustMode(mode);
    set({ trustProxy: joinTrust(mode, value) });
  };

  const envPublicHost = locked.publicOrigin ? parsePublicOrigin(state.effective.publicOrigin)?.hostname.toLowerCase() ?? null : null;
  const errors: FieldErrors = { ...validateAccess(draft, envPublicHost), ...serverErrors };
  const changes = changedFields(state.saved, draft, locked);
  const dirty = Object.keys(changes).length > 0;
  const canSave = dirty && Object.keys(errors).length === 0 && password.length > 0 && !busy;

  const doSave = async () => {
    setBusy(true);
    setError(null);
    try {
      const next = await saveAccessSettings(password, changes);
      onSaved(next);
    } catch (caught) {
      const failure = caught as AccountCallError;
      const fields = failure.detail?.fields;
      if (fields?.length) setServerErrors(Object.fromEntries(fields.map((f) => [f.field, f.message])) as FieldErrors);
      setError(failure.message || "Could not save the settings.");
      setBusy(false);
    }
  };

  const save = () => {
    const risk = riskyChanges(state, changes);
    if (risk.bypassOn || risk.passkeys) setConfirm(risk);
    else void doSave();
  };

  const applySuggestion = (suggest: NonNullable<AccessState["warnings"][number]["suggest"]>) => {
    if (suggest.trustProxy && !locked.trustProxy) setTrust(splitTrust(suggest.trustProxy).mode, suggest.trustProxy);
    if (suggest.bypassLocalhost && !locked.bypassLocalhost) set({ bypassLocalhost: suggest.bypassLocalhost });
  };
  const pageOrigin = typeof window !== "undefined" && window.location.protocol === "https:" ? window.location.origin : null;

  const d = state.detected;
  const proxyText = !d.forwardedPresent ? "none (a direct visit)" : d.proxyTrusted ? "yes, trusted" : "yes, not trusted";

  return (
    <form
      className="flex flex-col gap-4"
      onSubmit={(event) => {
        event.preventDefault();
        if (canSave) save();
      }}
    >
      <Row
        label="Sign-in on this computer"
        htmlFor={`${id}-bypass`}
        source={state.sources.bypassLocalhost}
        help="Visits made on the ADBoard computer itself (127.0.0.1 or localhost, with no proxy header) skip the sign-in. Automatic is on, and switches itself off once a public address or trusted proxy is set."
      >
        <select
          id={`${id}-bypass`}
          value={draft.bypassLocalhost}
          disabled={locked.bypassLocalhost}
          onChange={(event) => set({ bypassLocalhost: event.target.value as BypassMode })}
          className={fieldClass}
        >
          {(Object.keys(BYPASS_LABELS) as BypassMode[]).map((mode) => (
            <option key={mode} value={mode}>
              {BYPASS_LABELS[mode]}
              {mode === "auto" ? ` (now ${state.effective.bypassEffective ? "on" : "off"})` : mode === "on" ? ": skip the sign-in here" : ": always ask"}
            </option>
          ))}
        </select>
      </Row>

      <fieldset className="flex min-w-0 flex-col gap-3 rounded-xl border border-[var(--pc-line)] p-3" data-access-proxy>
        <legend className="px-1 text-sm font-medium text-[var(--pc-ink)]">Reverse proxy</legend>
        <Row
          label="Public address"
          htmlFor={`${id}-origin`}
          source={state.sources.publicOrigin}
          error={errors.publicOrigin}
          help="The address people type to reach ADBoard through the proxy. Used for passkeys, secure cookies and sign-in links."
        >
          <input
            id={`${id}-origin`}
            inputMode="url"
            autoCapitalize="none"
            spellCheck={false}
            placeholder="https://adboard.example.com"
            value={draft.publicOrigin}
            disabled={locked.publicOrigin}
            onChange={(event) => set({ publicOrigin: event.target.value })}
            className={fieldClass}
          />
          {pageOrigin && !locked.publicOrigin && draft.publicOrigin.trim() !== pageOrigin && (
            <button type="button" className="pc-toggle pc-toggle-sm h-auto min-h-9 max-w-full self-start whitespace-normal break-all py-1.5 text-left" onClick={() => set({ publicOrigin: pageOrigin })}>
              Use this page&apos;s address ({pageOrigin})
            </button>
          )}
        </Row>
        <Row
          label="Trusted proxy"
          htmlFor={`${id}-trust`}
          source={state.sources.trustProxy}
          error={errors.trustProxy}
          help="Only a proxy listed here is believed when it says who the visitor is (X-Forwarded-For and friends). Anyone else's headers are ignored."
        >
          <div className="flex min-w-0 flex-wrap items-center gap-2">
            <select
              aria-label="Trusted proxy mode"
              value={trustMode}
              disabled={locked.trustProxy}
              onChange={(event) => setTrust(event.target.value as TrustMode, splitTrust(draft.trustProxy).value)}
              className={fieldClass}
            >
              <option value="off">Off: believe no headers</option>
              <option value="hops">Number of proxies in front</option>
              <option value="list">These addresses</option>
            </select>
            {trustMode !== "off" && (
              <input
                id={`${id}-trust`}
                inputMode={trustMode === "hops" ? "numeric" : "text"}
                autoCapitalize="none"
                spellCheck={false}
                aria-label={trustMode === "hops" ? "Number of proxies" : "Proxy addresses"}
                placeholder={trustMode === "hops" ? "1" : "loopback, 10.0.0.0/8"}
                value={splitTrust(draft.trustProxy).value}
                disabled={locked.trustProxy}
                onChange={(event) => setTrust(trustMode, event.target.value)}
                className={cn(fieldClass, "min-w-[10rem] flex-1")}
              />
            )}
          </div>
          {!locked.trustProxy && (
            <button type="button" className="pc-toggle pc-toggle-sm h-auto min-h-9 max-w-full self-start whitespace-normal py-1.5 text-left" onClick={() => setTrust("list", "loopback")}>
              A proxy on this computer
            </button>
          )}
        </Row>
        <details className="min-w-0">
          <summary className="cursor-pointer text-sm text-[var(--pc-muted)]">Advanced</summary>
          <div className="mt-2">
            <Row
              label="Passkey domain"
              htmlFor={`${id}-rp`}
              source={state.sources.rpId}
              error={errors.rpId}
              help="Normally the public address's domain. Use a parent domain (example.com) to share passkeys between subdomains. Changing it stops existing passkeys working."
            >
              <input
                id={`${id}-rp`}
                autoCapitalize="none"
                spellCheck={false}
                placeholder="adboard.example.com"
                value={draft.rpId}
                disabled={locked.rpId}
                onChange={(event) => set({ rpId: event.target.value })}
                className={fieldClass}
              />
            </Row>
          </div>
        </details>
      </fieldset>

      {state.warnings.length > 0 && (
        <ul className="flex flex-col gap-2" data-access-warnings>
          {state.warnings.map((warning) => (
            <li
              key={warning.code}
              className={cn("rounded-xl border p-3 text-sm", warning.level === "warn" ? "border-[var(--pc-warn)] text-[var(--pc-ink)]" : "border-[var(--pc-line)] text-[var(--pc-muted)]")}
            >
              <p>{warning.message}</p>
              {warning.suggest && (
                <button type="button" className="pc-toggle pc-toggle-sm mt-2" onClick={() => applySuggestion(warning.suggest!)}>
                  Fill in the suggestion
                </button>
              )}
            </li>
          ))}
        </ul>
      )}

      <section className="rounded-xl border border-[var(--pc-line)] p-3" aria-label="What ADBoard sees right now" data-access-detected>
        <h4 className="mb-2 text-sm font-medium text-[var(--pc-ink)]">What ADBoard sees right now</h4>
        <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1 text-xs">
          <dt className="text-[var(--pc-muted)]">Your address</dt>
          <dd className="break-all font-mono text-[var(--pc-ink)]">
            {d.clientIp}
            {d.socketIp !== d.clientIp && ` (connected through ${d.socketIp})`}
          </dd>
          <dt className="text-[var(--pc-muted)]">Proxy headers</dt>
          <dd className="text-[var(--pc-ink)]">{proxyText}</dd>
          <dt className="text-[var(--pc-muted)]">Address in use</dt>
          <dd className="break-all font-mono text-[var(--pc-ink)]">{d.origin}</dd>
          <dt className="text-[var(--pc-muted)]">Passkey domain</dt>
          <dd className="break-all font-mono text-[var(--pc-ink)]">{d.rpId}</dd>
          <dt className="text-[var(--pc-muted)]">This visit</dt>
          <dd className="text-[var(--pc-ink)]">{d.viaBypass ? "Local, sign-in skipped" : "Signed in"}</dd>
        </dl>
      </section>

      <div className="flex min-w-0 flex-col gap-2">
        <label htmlFor={`${id}-password`} className="text-sm font-medium text-[var(--pc-ink)]">
          Your password<span className="sr-only">, to save the access and proxy settings</span>
        </label>
        <input
          id={`${id}-password`}
          type="password"
          autoComplete="current-password"
          value={password}
          onChange={(event) => {
            setPassword(event.target.value);
            setError(null);
          }}
          className={fieldClass}
        />
        <p className="text-xs text-[var(--pc-muted)]">These settings decide who is let in, so ADBoard asks again before saving.</p>
        {error && (
          <p role="alert" className="text-sm text-[var(--pc-warn)]">
            {error}
          </p>
        )}
        <div>
          <button type="submit" className="pc-toggle pc-toggle-md" disabled={!canSave} data-access-save>
            {busy ? "Saving…" : "Save changes"}
            <span className="sr-only"> to the access and proxy settings</span>
          </button>
        </div>
      </div>

      {confirm && (
        <ConfirmDialog
          title="Save these settings?"
          body={
            <ul className="list-disc pl-5">
              {confirm.bypassOn && <li>Anyone using this computer will no longer be asked to sign in to ADBoard. A proxy on this computer that sends no X-Forwarded-For or X-Real-IP header would count as a local visitor.</li>}
              {confirm.passkeys && <li>Passkeys made for the old domain stop working until you add them again. Your password keeps working.</li>}
            </ul>
          }
          confirmLabel="Save"
          busy={busy}
          onCancel={() => setConfirm(null)}
          onConfirm={() => {
            setConfirm(null);
            void doSave();
          }}
        />
      )}
    </form>
  );
}

"use client";

import { useEffect, useId, useRef, useState } from "react";
import { cn } from "@/lib/utils";
import { createMcpToken, fetchMcpSettings, saveMcpSettings, type AccountCallError } from "@/lib/api/auth";
import { sourceLabel, type SourceInfo } from "@/lib/desk/access-settings-core";
import {
  accountLabel,
  accountNeeded,
  addressNotes,
  changedFields,
  claudeCommand,
  draftOf,
  isLocked,
  needsNewToken,
  riskyChanges,
  type McpDraft,
  type McpState,
} from "@/lib/desk/mcp-settings-core";
import { fieldClass, Row } from "@/components/adboard/desk/access-settings";
import { ConfirmDialog } from "@/components/adboard/desk/bits";
import { useAgentSessionInfo } from "@/components/adboard/sign-in-gate";
import { SwitchRow } from "@/components/ui/switch";

/** A value to take elsewhere, as the one-time setup link in Users is shown. */
function CopyField({ label, value, name }: { label: string; value: string; name: string }) {
  const [copied, setCopied] = useState<string | null>(null);
  const input = useRef<HTMLInputElement>(null);
  return (
    <div className="flex min-w-0 flex-wrap gap-2">
      <input ref={input} readOnly aria-label={label} value={value} onFocus={(event) => event.currentTarget.select()} className={cn(fieldClass, "min-w-0 flex-1 font-mono text-xs")} data-mcp-value={name} data-mono />
      <button
        type="button"
        className="pc-toggle pc-toggle-md"
        aria-label={`Copy ${label.toLowerCase()}`}
        onClick={() => {
          // No clipboard on a plain-http page from another computer: select it, ready for Ctrl+C.
          if (!navigator.clipboard) input.current?.focus();
          else void navigator.clipboard.writeText(value).then(() => setCopied(value), () => input.current?.focus());
        }}
      >
        {copied === value ? "Copied" : "Copy"}
      </button>
    </div>
  );
}

function Locked({ source }: { source: SourceInfo }) {
  if (!isLocked(source)) return null;
  return (
    <p className="text-xs text-[var(--pc-warn)]" data-locked>
      {sourceLabel(source)}. Change it there, not here.
    </p>
  );
}

/** The MCP server's switches, account, token and address, saved on the ADBoard computer and applied at once. */
export function McpBody() {
  const session = useAgentSessionInfo();
  const [loaded, setLoaded] = useState<{ data?: McpState; error?: string } | null>(null);
  const hasAccount = session.authRequired;

  useEffect(() => {
    if (!hasAccount) return;
    let cancelled = false;
    fetchMcpSettings()
      .then((data) => {
        if (!cancelled) setLoaded({ data });
      })
      .catch((error: unknown) => {
        if (!cancelled) setLoaded({ error: error instanceof Error ? error.message : "Could not load the settings." });
      });
    return () => {
      cancelled = true;
    };
  }, [hasAccount]);

  if (!hasAccount) {
    return (
      <p className="text-sm text-[var(--pc-muted)]" data-mcp-needs-password>
        Set a password first, under Account. An MCP client acts as one of your accounts.
      </p>
    );
  }
  if (!loaded) return <p className="text-xs text-[var(--pc-muted)]">Loading…</p>;
  if (!loaded.data) return <p role="alert" className="text-sm text-[var(--pc-warn)]">{loaded.error}</p>;
  return <McpForm state={loaded.data} onState={(data) => setLoaded({ data })} />;
}

type Ask = { kind: "risk"; control: boolean; remote: boolean } | { kind: "replace" };

function McpForm({ state, onState }: { state: McpState; onState: (next: McpState) => void }) {
  const id = useId();
  const [draft, setDraft] = useState<McpDraft>(() => draftOf(state));
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string[] | null>(null);
  const [token, setToken] = useState<string | null>(null);
  const [ask, setAsk] = useState<Ask | null>(null);

  const set = (patch: Partial<McpDraft>) => {
    setDraft((d) => ({ ...d, ...patch }));
    setError(null);
    setNotice(null);
  };
  const changes = changedFields(state, draft);
  const dirty = Object.keys(changes).length > 0;
  const accountError = accountNeeded(state, draft);
  const canSave = dirty && !accountError && password.length > 0 && !busy;
  const tokenLocked = isLocked(state.sources.token);

  const run = async (work: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      await work();
    } catch (caught) {
      setError((caught as AccountCallError).message || "Could not save the settings.");
    } finally {
      setBusy(false);
    }
  };

  const newToken = async () => {
    const next = await createMcpToken(password);
    setToken(next.newToken ?? null);
    onState(next);
    return next;
  };

  const doSave = () =>
    run(async () => {
      // Switching on with no token yet: make one first, so there is something for a client to sign in with.
      if (needsNewToken(state, draft)) await newToken();
      const next = await saveMcpSettings(password, changes);
      onState(next);
      setDraft(draftOf(next));
      setPassword("");
      setNotice(next.changed ?? []);
    });

  const save = () => {
    const risk = riskyChanges(changes);
    if (risk) setAsk({ kind: "risk", ...risk });
    else void doSave();
  };

  const replaceToken = () =>
    run(async () => {
      await newToken();
      setNotice(["New MCP token"]);
    });

  return (
    <form
      className="flex flex-col gap-4"
      data-mcp-settings
      onSubmit={(event) => {
        event.preventDefault();
        if (canSave) save();
      }}
    >
      {notice && (
        <div role="status" className="rounded-xl border border-[var(--pc-line)] p-3 text-sm text-[var(--pc-signal)]" data-mcp-saved>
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

      {token && (
        <section className="flex min-w-0 flex-col gap-2 rounded-xl border border-[var(--pc-warn)] p-3" aria-label="New token" data-mcp-new-token>
          <p className="text-sm text-[var(--pc-ink)]">Copy the token now. It will not be shown again.</p>
          <CopyField label="Token" name="token" value={token} />
          <p className="text-xs text-[var(--pc-muted)]">Or add the server to Claude Code with this command:</p>
          <CopyField label="Command" name="command" value={claudeCommand(state.url, token)} />
        </section>
      )}

      {state.problem && (
        <p role="alert" className="rounded-xl border border-[var(--pc-warn)] p-3 text-sm text-[var(--pc-ink)]" data-mcp-problem>
          Switched on, but no client can sign in: {state.problem}
        </p>
      )}

      <div className="flex flex-col gap-1">
        <SwitchRow
          label="MCP server"
          description="AI clients that speak MCP can use ADBoard at the address below."
          checked={draft.enabled}
          disabled={busy || isLocked(state.sources.enabled)}
          onChange={(event) => set({ enabled: event.target.checked })}
          data-mcp-enabled
        />
        <Locked source={state.sources.enabled} />
        <SwitchRow
          label="Allow control"
          description="Tap, type, run macros for real, record screens, run shell commands, move or delete files and macros, and install, change or remove apps. Off: clients only look, and try macros without touching the phone."
          checked={draft.control}
          disabled={busy || isLocked(state.sources.control)}
          onChange={(event) => set({ control: event.target.checked })}
          data-mcp-control
        />
        <Locked source={state.sources.control} />
        <SwitchRow
          label="Allow other computers"
          description="Off: only programs on the ADBoard computer can connect."
          checked={draft.remote}
          disabled={busy || isLocked(state.sources.remote)}
          onChange={(event) => set({ remote: event.target.checked })}
          data-mcp-remote
        />
        <Locked source={state.sources.remote} />
      </div>

      <Row
        label="MCP acts as"
        htmlFor={`${id}-account`}
        source={state.sources.account}
        error={accountError ?? undefined}
        help="A client gets this account's access to each phone. A Standard account limits what it can reach."
      >
        <select id={`${id}-account`} value={draft.userId} disabled={busy || isLocked(state.sources.account)} onChange={(event) => set({ userId: event.target.value })} className={fieldClass} data-mcp-account>
          <option value="">{isLocked(state.sources.account) ? (state.account?.username ?? "Unknown account") : "Choose an account"}</option>
          {state.accounts.map((account) => (
            <option key={account.id} value={account.id}>
              {accountLabel(account)}
            </option>
          ))}
        </select>
      </Row>

      <div className="flex min-w-0 flex-col gap-1.5">
        <h4 className="text-sm font-medium text-[var(--pc-ink)]">Address for clients</h4>
        <CopyField label="Address" name="url" value={state.url} />
        {addressNotes(state).map((note) => (
          <p key={note} className="text-xs text-[var(--pc-muted)]" data-mcp-note>
            {note}
          </p>
        ))}
      </div>

      <div className="flex min-w-0 flex-col gap-1.5">
        <h4 className="text-sm font-medium text-[var(--pc-ink)]">Token</h4>
        <p className="text-xs text-[var(--pc-muted)]" data-mcp-token-state>
          {!state.token.set
            ? "No token yet. One is made when you switch the server on."
            : state.token.createdAt
              ? `A token was made ${new Date(state.token.createdAt).toLocaleString([], { dateStyle: "medium", timeStyle: "short" })}. It cannot be shown again.`
              : "A token is set."}
        </p>
        <Locked source={state.sources.token} />
      </div>

      <div className="flex min-w-0 flex-col gap-2">
        <label htmlFor={`${id}-password`} className="text-sm font-medium text-[var(--pc-ink)]">
          Your password<span className="sr-only">, to save the MCP server settings</span>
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
        <p className="text-xs text-[var(--pc-muted)]">These settings let programs use your phones, so ADBoard asks again before changing them.</p>
        {error && (
          <p role="alert" className="text-sm text-[var(--pc-warn)]">
            {error}
          </p>
        )}
        <div className="flex flex-wrap gap-2">
          <button type="submit" className="pc-toggle pc-toggle-md" disabled={!canSave} data-mcp-save>
            {busy ? "Saving…" : "Save changes"}
            <span className="sr-only"> to the MCP server settings</span>
          </button>
          {state.token.set && !tokenLocked && (
            <button type="button" className="pc-toggle pc-toggle-md" disabled={busy || !password} onClick={() => setAsk({ kind: "replace" })} data-mcp-replace>
              Replace token
            </button>
          )}
        </div>
      </div>

      {ask && (
        <ConfirmDialog
          title={ask.kind === "replace" ? "Replace the token?" : "Let MCP clients do more?"}
          body={
            ask.kind === "replace" ? (
              <p>Clients using the old token stop working at once.</p>
            ) : (
              <ul className="list-disc pl-5">
                {ask.control && <li>Clients will be able to tap, type, run macros and move files on the phones this account controls.</li>}
                {ask.remote && <li>Other computers on your network can connect. Without HTTPS the token travels unencrypted.</li>}
              </ul>
            )
          }
          confirmLabel={ask.kind === "replace" ? "Replace" : "Save"}
          busy={busy}
          onCancel={() => setAsk(null)}
          onConfirm={() => {
            const kind = ask.kind;
            setAsk(null);
            void (kind === "replace" ? replaceToken() : doSave());
          }}
        />
      )}
    </form>
  );
}

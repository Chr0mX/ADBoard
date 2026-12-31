"use client";

import {
  createContext,
  useContext,
  useEffect,
  useRef,
  useState,
  type FormEvent,
  type ReactNode,
} from "react";
import { KeyRound } from "lucide-react";
import { useBackCloses } from "@/hooks/use-back-closes";
import { useFocusTrap } from "@/hooks/use-focus-trap";
import { Button } from "@/components/ui/button";
import { codeReady } from "@/lib/access/two-step";
import { SESSION_ENDED_EVENT, SignInExpiredError, changePassword, fetchAgentSession, signIn, signInWithCode, signInWithPasskey, signOut, type AgentSession } from "@/lib/api/auth";
import { setGlobalAdminSession } from "@/lib/access/session-flags";
import { loginUrl } from "@/lib/api/next-url";
import { passkeyError, passkeyUnavailableReason } from "@/lib/api/passkeys";
import { usePasskeysSupported } from "@/hooks/use-passkeys-supported";
import { SecurityBody } from "@/components/adboard/desk/security-panel";
import {
  NO_CAPABILITIES,
  OPEN_CAPABILITIES,
  MIN_PASSWORD,
  type Capabilities,
  type Role,
} from "@/lib/access/access-core";

interface SessionInfo {
  /** An account exists, so Account / Sign out make sense. */
  authRequired: boolean;
  username: string | null;
  /** The name shown for the signed-in person (display name, else username). */
  displayName: string | null;
  role: Role | null;
  /** Global Admins (and a direct visit from the ADBoard computer, or an install with no accounts) see everything. */
  isGlobalAdmin: boolean;
  /** What this person may open; the agent enforces the same rules whatever the page shows. */
  capabilities: Capabilities;
  /** No account yet on a direct LAN visit: offer "Set password". */
  canSetPassword: boolean;
  /** Signed in only because this is a direct visit from the ADBoard computer (nothing to sign out of). */
  viaBypass: boolean;
  signOut: () => void;
  openAccount: () => void;
}

export const SessionContext = createContext<SessionInfo>({
  authRequired: false,
  username: null,
  displayName: null,
  role: null,
  isGlobalAdmin: true,
  capabilities: OPEN_CAPABILITIES,
  canSetPassword: false,
  viaBypass: false,
  signOut: () => {},
  openAccount: () => {},
});

export function useAgentSessionInfo() {
  return useContext(SessionContext);
}

interface ReadyState {
  kind: "ready";
  authRequired: boolean;
  username: string | null;
  displayName: string | null;
  role: Role | null;
  isGlobalAdmin: boolean;
  capabilities: Capabilities;
  mustChangePassword: boolean;
  canSetPassword: boolean;
  viaBypass: boolean;
  /** The agent says this browser is no longer signed in. The app stays on screen so nothing in it is lost; a notice offers sign-in. */
  signedOut?: boolean;
}

type GateState = { kind: "checking" } | ReadyState | { kind: "redirecting" } | { kind: "blocked" } | { kind: "local-setup" };

/** The open state: no accounts, an older agent, or an agent that cannot be reached (the app shows its own error). */
const OPEN_STATE: ReadyState = {
  kind: "ready",
  authRequired: false,
  username: null,
  displayName: null,
  role: null,
  isGlobalAdmin: true,
  capabilities: OPEN_CAPABILITIES,
  mustChangePassword: false,
  canSetPassword: false,
  viaBypass: false,
};

function readyFrom(session: AgentSession): ReadyState {
  if (!session.authRequired) return { ...OPEN_STATE, canSetPassword: Boolean(session.canSetPassword) };
  // An agent from before accounts sends neither field: it restricts nothing.
  const legacy = session.isGlobalAdmin === undefined && !session.capabilities;
  const isGlobalAdmin = legacy ? true : Boolean(session.isGlobalAdmin);
  return {
    kind: "ready",
    authRequired: true,
    username: session.username ?? null,
    displayName: session.displayName ?? session.username ?? null,
    role: session.role ?? (isGlobalAdmin ? "global_admin" : "standard"),
    isGlobalAdmin,
    capabilities: session.capabilities ?? (isGlobalAdmin ? OPEN_CAPABILITIES : NO_CAPABILITIES),
    mustChangePassword: Boolean(session.mustChangePassword),
    canSetPassword: Boolean(session.canSetPassword),
    viaBypass: Boolean(session.viaBypass),
  };
}

/** How often a page left open asks whether it is still signed in and what the person may still open. */
const SESSION_RECHECK_MS = 30_000;

/**
 * Sends the browser to the login page when the agent has an account and this browser is not signed in
 * (a page opened from a bookmark is redirected by the agent already; this catches a session that ended while
 * the app was open, such as an account an admin just disabled), otherwise renders the app straight away.
 */
export function SignInGate({ children }: { children: ReactNode }) {
  const [state, setState] = useState<GateState>({ kind: "checking" });
  const [accountOpen, setAccountOpen] = useState(false);

  useEffect(() => {
    let cancelled = false;
    const check = (first: boolean) =>
      fetchAgentSession()
        .then((session) => {
          if (cancelled) return;
          if (!session) {
            setGlobalAdminSession(true);
            setState(OPEN_STATE);
          }
          else if (session.proxyBlocked) setState({ kind: "blocked" });
          else if (!session.authRequired && session.localSetupRequired) setState({ kind: "local-setup" });
          else if (session.authRequired && !session.authenticated) {
            if (first) {
              setState({ kind: "redirecting" });
              window.location.replace(loginUrl(`${window.location.pathname}${window.location.search}`));
            } else {
              // Signed out while the app was open (the account was disabled, the agent restarted, the session ended):
              // keep what is on screen and say so, instead of throwing the page away mid-task.
              setState((current) => (current.kind === "ready" ? { ...current, signedOut: true } : current));
            }
          } else {
            const next = readyFrom(session);
            // Code outside React (the shared-store sync, the event poll) asks this; set it before the app mounts.
            setGlobalAdminSession(next.isGlobalAdmin);
            // Only replace the state when something the page shows has changed (a re-check must not re-render the app).
            setState((current) => (current.kind === "ready" && !current.signedOut && sameReady(current, next) ? current : next));
          }
        })
        .catch(() => {
          // Agent unreachable: let the app show its own connection error.
          if (!cancelled && first) setState(OPEN_STATE);
        });
    void check(true);
    const timer = window.setInterval(() => void check(false), SESSION_RECHECK_MS);
    // A burst of refused calls asks once.
    let last = 0;
    const onFocus = () => {
      if (Date.now() - last < 1500) return;
      last = Date.now();
      void check(false);
    };
    window.addEventListener("focus", onFocus);
    window.addEventListener(SESSION_ENDED_EVENT, onFocus);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
      window.removeEventListener("focus", onFocus);
      window.removeEventListener(SESSION_ENDED_EVENT, onFocus);
    };
  }, []);

  if (state.kind === "checking" || state.kind === "redirecting") {
    return <Screen><p className="text-xs text-[var(--pc-muted)]">{state.kind === "checking" ? "Connecting…" : "Opening the sign-in page…"}</p></Screen>;
  }
  if (state.kind === "blocked") {
    return <ProxyBlocked />;
  }
  if (state.kind === "local-setup") {
    return <LocalSetupRequired />;
  }
  if (state.mustChangePassword) {
    // Nothing of the app is loaded until the person has chosen their own password.
    return (
      <Screen>
        <AccountDialog
          hasAccount
          forced
          canRename={false}
          username={state.username}
          onClose={() => {}}
          onSaved={() => window.location.reload()}
        />
      </Screen>
    );
  }

  const info: SessionInfo = {
    authRequired: state.authRequired,
    username: state.username,
    displayName: state.displayName,
    role: state.role,
    isGlobalAdmin: state.isGlobalAdmin,
    capabilities: state.capabilities,
    canSetPassword: state.canSetPassword,
    viaBypass: state.viaBypass,
    signOut: () => {
      void signOut().finally(() => window.location.reload());
    },
    openAccount: () => setAccountOpen(true),
  };
  return (
    <SessionContext.Provider value={info}>
      {children}
      {state.signedOut && <SignedOutNotice />}
      {accountOpen && (
        <AccountDialog
          hasAccount={state.authRequired}
          canRename={state.isGlobalAdmin}
          username={state.username}
          onClose={() => setAccountOpen(false)}
          onSaved={(username) => {
            setAccountOpen(false);
            setState({ ...state, authRequired: true, username, displayName: state.displayName ?? username, canSetPassword: false, viaBypass: false });
          }}
        />
      )}
    </SessionContext.Provider>
  );
}

/** Over the running app when its sign-in has ended. The app underneath is left alone. */
function SignedOutNotice() {
  const ref = useRef<HTMLDivElement>(null);
  useFocusTrap(ref);
  return (
    <div className="fixed inset-0 z-[var(--z-notice)] grid place-items-center bg-black/60 p-4" data-signed-out>
      <div
        ref={ref}
        role="alertdialog"
        aria-modal="true"
        aria-labelledby="adboard-signed-out-title"
        className="flex w-full max-w-sm flex-col gap-3 rounded-2xl border border-[var(--pc-line)] bg-[var(--pc-panel)] p-5 shadow-lg"
      >
        <h2 id="adboard-signed-out-title" className="t-heading text-[var(--pc-ink)]">
          You were signed out
        </h2>
        <p className="text-sm leading-relaxed text-[var(--pc-muted)]">
          The sign-in for this browser has ended (it timed out, somebody ended it, or ADBoard restarted without its saved sign-ins).
          What is on the page is still here; macros that were running keep going on the ADBoard computer.
        </p>
        <button
          type="button"
          className="pc-toggle pc-toggle-md px-4"
          onClick={() => window.location.replace(loginUrl(`${window.location.pathname}${window.location.search}`))}
        >
          Sign in again
        </button>
      </div>
    </div>
  );
}

function sameReady(a: ReadyState, b: ReadyState): boolean {
  return (
    a.authRequired === b.authRequired &&
    a.username === b.username &&
    a.displayName === b.displayName &&
    a.role === b.role &&
    a.isGlobalAdmin === b.isGlobalAdmin &&
    a.mustChangePassword === b.mustChangePassword &&
    a.canSetPassword === b.canSetPassword &&
    a.viaBypass === b.viaBypass &&
    JSON.stringify(a.capabilities) === JSON.stringify(b.capabilities)
  );
}

/** Shown when ADBoard is reached through a proxy but no password exists yet. */
export function ProxyBlocked() {
  return (
    <Screen>
      <Card title="Password required for remote access">
        <p className="text-sm leading-relaxed text-[var(--pc-muted)]">
          ADBoard is being reached through a reverse proxy, but no password is set. Anyone who
          can open this address could control the phones.
        </p>
        <p className="text-sm leading-relaxed text-[var(--pc-muted)]">
          Open ADBoard on the host&apos;s own network and choose <strong className="text-[var(--pc-ink)]">Set password</strong>,
          or start it with{" "}
          <code className="font-mono text-[var(--pc-ink)] [overflow-wrap:anywhere]">ADBOARD_PASSWORD</code>. If
          Cloudflare Access already protects this address, set{" "}
          <code className="font-mono text-[var(--pc-ink)] [overflow-wrap:anywhere]">ADBOARD_ALLOW_PROXY_WITHOUT_PASSWORD=1</code>{" "}
          instead.
        </p>
      </Card>
    </Screen>
  );
}

/** No password yet and this visitor is not on the ADBoard computer: the agent keeps its token to itself. */
export function LocalSetupRequired() {
  return (
    <Screen>
      <Card title="Set a password on the ADBoard computer first">
        <p className="text-sm leading-relaxed text-[var(--pc-muted)]">
          ADBoard has no password yet, so only the computer it runs on may use it. Anyone else on this network
          could otherwise control the phones.
        </p>
        <p className="text-sm leading-relaxed text-[var(--pc-muted)]">
          Open ADBoard on that computer and choose <strong className="text-[var(--pc-ink)]">Set password</strong>, or
          start it with{" "}
          <code className="font-mono text-[var(--pc-ink)] [overflow-wrap:anywhere]">ADBOARD_PASSWORD</code>. Then
          sign in here.
        </p>
      </Card>
    </Screen>
  );
}

export const inputClass =
  "h-11 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-paper)] px-3 text-[var(--pc-ink)] outline-none focus-visible:border-[var(--pc-accent)]";
export const primaryClass =
  "h-11 rounded-xl bg-[var(--pc-accent-fill)] text-white hover:bg-[var(--pc-accent-fill)]/90";

export function Field({ id, label, children }: { id: string; label: string; children: ReactNode }) {
  return (
    <div className="flex flex-col gap-1.5">
      <label htmlFor={id} className="text-sm text-[var(--pc-muted)]">
        {label}
      </label>
      {children}
    </div>
  );
}

/**
 * The login form: a passkey button first when one is registered, and the username and password form always,
 * so a missing, cancelled or failed passkey never locks anyone out.
 */
export function SignInForm({
  passkeyAvailable,
  singleAccount = true,
  onSignedIn,
}: {
  passkeyAvailable: boolean;
  /** With one account a passkey needs no name; with several the person says whose it is first. */
  singleAccount?: boolean;
  onSignedIn: (username: string | null) => void;
}) {
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [passkeyNote, setPasskeyNote] = useState<string | null>(null);
  /** The password was right; the code comes next. */
  const [challenge, setChallenge] = useState<string | null>(null);
  const passwordRef = useRef<HTMLInputElement>(null);
  const usernameRef = useRef<HTMLInputElement>(null);
  const supported = usePasskeysSupported();
  const unavailable = passkeyAvailable && !supported ? passkeyUnavailableReason() : null;

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (!username.trim() || !password || busy) return;
    setBusy(true);
    setError(null);
    try {
      const answer = await signIn(username.trim(), password);
      if ("challenge" in answer) {
        setPassword("");
        setBusy(false);
        setChallenge(answer.challenge);
        return;
      }
      onSignedIn(username.trim());
    } catch (err) {
      setError(err instanceof Error ? err.message : "Sign-in failed.");
      setBusy(false);
    }
  };

  const usePasskey = async () => {
    if (busy) return;
    if (!singleAccount && !username.trim()) {
      setPasskeyNote("Enter your username first, then choose Sign in with a passkey.");
      usernameRef.current?.focus();
      return;
    }
    setBusy(true);
    setError(null);
    setPasskeyNote(null);
    try {
      await signInWithPasskey(singleAccount ? undefined : username);
      const session = await fetchAgentSession().catch(() => null);
      onSignedIn(session?.username ?? null);
    } catch (err) {
      const { message, cancelled } = passkeyError(err);
      // Whatever went wrong, the password is the way in.
      setPasskeyNote(`${cancelled ? message : err instanceof Error && err.message ? err.message : message} Use your username and password instead.`);
      setBusy(false);
      passwordRef.current?.focus();
    }
  };

  if (challenge) {
    return (
      <CodeForm
        challenge={challenge}
        onSignedIn={() => onSignedIn(username.trim())}
        onBack={(reason) => {
          setChallenge(null);
          setError(reason);
        }}
      />
    );
  }

  return (
    <Screen>
      <Card title="Sign in to ADBoard">
        {passkeyAvailable && supported && (
          <div className="flex flex-col gap-2" data-passkey-signin>
            <Button type="button" onClick={usePasskey} disabled={busy} className={`${primaryClass} gap-2`}>
              <KeyRound className="size-4" aria-hidden />
              {busy ? "Waiting for your passkey…" : "Sign in with a passkey"}
            </Button>
            {passkeyNote && (
              <p role="status" className="text-sm text-[var(--pc-warn)]">
                {passkeyNote}
              </p>
            )}
            <div className="flex items-center gap-3 text-xs text-[var(--pc-muted)]" aria-hidden>
              <span className="h-px flex-1 bg-[var(--pc-line)]" />
              or use your password
              <span className="h-px flex-1 bg-[var(--pc-line)]" />
            </div>
          </div>
        )}
        {unavailable && (
          <p className="text-sm leading-relaxed text-[var(--pc-muted)]" data-passkey-unavailable>
            {unavailable} You can still sign in with your password.
          </p>
        )}
        <form onSubmit={submit} className="flex flex-col gap-3" data-sign-in>
          <Field id="adboard-username" label="Username">
            <input
              id="adboard-username"
              ref={usernameRef}
              name="username"
              autoComplete="username webauthn"
              autoCapitalize="none"
              autoFocus={!passkeyAvailable}
              value={username}
              onChange={(event) => setUsername(event.target.value)}
              className={inputClass}
            />
          </Field>
          <Field id="adboard-password" label="Password">
            <input
              id="adboard-password"
              ref={passwordRef}
              name="password"
              type="password"
              autoComplete="current-password"
              value={password}
              onChange={(event) => setPassword(event.target.value)}
              className={inputClass}
            />
          </Field>
          {error && (
            <p role="alert" className="text-sm text-[var(--pc-warn)]">
              {error}
            </p>
          )}
          <Button type="submit" disabled={busy || !username.trim() || !password} className={passkeyAvailable && supported ? "h-11 rounded-xl border border-[var(--pc-line)] bg-transparent text-[var(--pc-ink)] hover:bg-[var(--pc-line)]/40" : primaryClass}>
            {busy ? "Signing in…" : "Sign in"}
          </Button>
        </form>
      </Card>
    </Screen>
  );
}

/** Two-step sign-in, after the password: the code from the app, or a recovery code in the same field. */
export function CodeForm({ challenge, onSignedIn, onBack }: { challenge: string; onSignedIn: () => void; onBack: (reason: string | null) => void }) {
  const [code, setCode] = useState("");
  const [recovery, setRecovery] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const field = useRef<HTMLInputElement>(null);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy || !codeReady(code)) return;
    setBusy(true);
    setError(null);
    try {
      await signInWithCode(challenge, code);
      onSignedIn();
    } catch (err) {
      const message = err instanceof Error ? err.message : "Sign-in failed.";
      if (err instanceof SignInExpiredError) {
        onBack(message);
        return;
      }
      setError(message);
      setBusy(false);
      setCode("");
      field.current?.focus();
    }
  };

  return (
    <Screen>
      <Card title={recovery ? "Enter a recovery code" : "Enter your code"}>
        <p className="text-sm leading-relaxed text-[var(--pc-muted)]">
          {recovery ? "One of the codes you saved when you set up two-step sign-in. Each one works once." : "Open your authenticator app and type the 6-digit code it shows for ADBoard."}
        </p>
        <form onSubmit={submit} className="flex flex-col gap-3" data-sign-in-code>
          <Field id="adboard-code" label={recovery ? "Recovery code" : "Code"}>
            <input
              key={recovery ? "recovery" : "app"}
              id="adboard-code"
              ref={field}
              name="code"
              inputMode={recovery ? "text" : "numeric"}
              autoComplete={recovery ? "off" : "one-time-code"}
              autoCapitalize="none"
              spellCheck={false}
              autoFocus
              value={code}
              onChange={(event) => setCode(event.target.value)}
              className={`${inputClass} font-mono`}
            />
          </Field>
          {error && (
            <p role="alert" className="text-sm text-[var(--pc-warn)]">
              {error}
            </p>
          )}
          <Button type="submit" disabled={busy || !codeReady(code)} className={primaryClass}>
            {busy ? "Signing in…" : "Sign in"}
          </Button>
          <div className="flex flex-wrap gap-2">
            <Button
              type="button"
              variant="ghost"
              className="h-11 flex-1 rounded-xl text-[var(--pc-ink)]"
              onClick={() => {
                setRecovery(!recovery);
                setCode("");
                setError(null);
              }}
            >
              {recovery ? "Use the app instead" : "Use a recovery code"}
            </Button>
            <Button type="button" variant="ghost" className="h-11 flex-1 rounded-xl text-[var(--pc-ink)]" onClick={() => onBack(null)}>
              Back
            </Button>
          </div>
        </form>
      </Card>
    </Screen>
  );
}

function AccountDialog({
  hasAccount,
  username,
  onClose,
  onSaved,
  forced = false,
  canRename = true,
}: {
  hasAccount: boolean;
  username: string | null;
  onClose: () => void;
  onSaved: (username: string) => void;
  /** An admin set this password: it must be replaced before anything else (no cancel, no Escape). */
  forced?: boolean;
  /** Only a Global Admin changes a username. */
  canRename?: boolean;
}) {
  const [name, setName] = useState(username ?? "admin");
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const [confirm, setConfirm] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const dialogRef = useRef<HTMLDivElement>(null);
  useFocusTrap(dialogRef);
  useBackCloses(onClose, !forced);

  useEffect(() => {
    if (forced) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.stopPropagation();
      onClose();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [onClose, forced]);

  const problem =
    canRename && !name.trim()
      ? "Enter a username."
      : next.length < MIN_PASSWORD
        ? `Use at least ${MIN_PASSWORD} characters.`
        : next !== confirm
          ? "The new passwords do not match."
          : hasAccount && !current
            ? "Enter your current password."
            : null;

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (problem || busy) {
      setError(problem);
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await changePassword({
        currentPassword: hasAccount ? current : undefined,
        username: canRename ? name.trim() : undefined,
        newPassword: next,
      });
      onSaved(canRename ? name.trim() : (username ?? name.trim()));
    } catch (err) {
      setError(err instanceof Error ? err.message : "Could not save the password.");
      setBusy(false);
    }
  };

  return (
    <div
      ref={dialogRef}
      role="dialog"
      aria-modal="true"
      aria-labelledby="adboard-account-title"
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4"
      onPointerDown={(event) => {
        if (!forced && event.target === event.currentTarget) onClose();
      }}
    >
      <section className="flex max-h-[calc(100dvh-2rem)] w-full max-w-sm flex-col gap-4 overflow-y-auto rounded-2xl border border-[var(--pc-line)] bg-[var(--pc-panel)] p-6 shadow-lg">
        <h2 id="adboard-account-title" className="font-display text-xl font-semibold text-[var(--pc-ink)]">
          {forced ? "Choose your own password" : hasAccount ? "Change password" : "Set a password"}
        </h2>
        {forced && (
          <p className="text-sm leading-relaxed text-[var(--pc-muted)]">
            An admin set the password you just used. Choose your own to continue.
          </p>
        )}
        {!hasAccount && (
          <p className="text-sm leading-relaxed text-[var(--pc-muted)]">
            Required before ADBoard can be reached through a reverse proxy or Cloudflare. Anyone
            opening it from outside will have to sign in.
          </p>
        )}
        <form onSubmit={submit} className="flex flex-col gap-3" data-account-form>
          {canRename ? (
            <Field id="adboard-account-username" label="Username">
              <input
                id="adboard-account-username"
                autoComplete="username"
                autoCapitalize="none"
                value={name}
                onChange={(event) => setName(event.target.value)}
                className={inputClass}
              />
            </Field>
          ) : (
            <p className="text-sm text-[var(--pc-muted)]">
              Signed in as <strong className="text-[var(--pc-ink)]">{username}</strong>
            </p>
          )}
          {hasAccount && (
            <Field id="adboard-current-password" label="Current password">
              <input
                id="adboard-current-password"
                type="password"
                autoComplete="current-password"
                autoFocus
                value={current}
                onChange={(event) => setCurrent(event.target.value)}
                className={inputClass}
              />
            </Field>
          )}
          <Field id="adboard-new-password" label="New password">
            <input
              id="adboard-new-password"
              type="password"
              autoComplete="new-password"
              autoFocus={!hasAccount}
              value={next}
              onChange={(event) => setNext(event.target.value)}
              className={inputClass}
            />
          </Field>
          <Field id="adboard-confirm-password" label="Confirm new password">
            <input
              id="adboard-confirm-password"
              type="password"
              autoComplete="new-password"
              value={confirm}
              onChange={(event) => setConfirm(event.target.value)}
              className={inputClass}
            />
          </Field>
          {hasAccount && (
            <p className="text-xs text-[var(--pc-muted)]">Other browsers signed in to ADBoard will be signed out.</p>
          )}
          {error && (
            <p role="alert" className="text-sm text-[var(--pc-warn)]">
              {error}
            </p>
          )}
          <div className="flex gap-2">
            {forced ? (
              <Button type="button" variant="ghost" onClick={() => void signOut().finally(() => window.location.reload())} className="h-11 flex-1 rounded-xl text-[var(--pc-ink)]">
                Sign out
              </Button>
            ) : (
              <Button type="button" variant="ghost" onClick={onClose} className="h-11 flex-1 rounded-xl text-[var(--pc-ink)]">
                Cancel
              </Button>
            )}
            <Button type="submit" disabled={busy} className={`${primaryClass} flex-1`}>
              {busy ? "Saving…" : hasAccount ? "Change password" : "Set password"}
            </Button>
          </div>
        </form>
        {hasAccount && !forced && (
          // Everyone manages their own passkeys here (Settings is for Global Admins).
          <div className="flex flex-col gap-3 border-t border-[var(--pc-line)] pt-4">
            <h3 className="font-display text-base font-semibold text-[var(--pc-ink)]">Other ways to sign in, and browsers</h3>
            <SecurityBody />
          </div>
        )}
      </section>
    </div>
  );
}

export function Screen({ children }: { children: ReactNode }) {
  return (
    <div className="pc-shell fixed flex flex-col items-center justify-center overflow-auto p-4">
      <div className="pc-atmosphere" aria-hidden />
      <div className="relative z-10 flex w-full justify-center px-4">{children}</div>
    </div>
  );
}

export function Card({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="flex w-full max-w-sm flex-col gap-4 rounded-2xl border border-[var(--pc-line)] bg-[var(--pc-panel)] p-6 shadow-lg">
      <h1 className="font-display text-xl font-semibold tracking-tight text-[var(--pc-ink)]">{title}</h1>
      {children}
    </section>
  );
}

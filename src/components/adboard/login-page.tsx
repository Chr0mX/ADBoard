"use client";

import Link from "next/link";
import { useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { fetchAgentSession, signInWithSetupLink } from "@/lib/api/auth";
import { safeNext } from "@/lib/api/next-url";
import { MIN_PASSWORD, passwordProblem, setupTokenFrom } from "@/lib/access/access-core";
import { Card, CodeForm, Field, ProxyBlocked, Screen, SignInForm, inputClass, primaryClass } from "@/components/adboard/sign-in-gate";

type State =
  | { kind: "checking" }
  | { kind: "form"; passkeyAvailable: boolean; singleAccount: boolean }
  | { kind: "setup"; token: string }
  | { kind: "blocked" }
  | { kind: "open" };

/** Where to go once signed in: the `next` the agent put in the address, if it is a path on this site. */
function destination(): string {
  return safeNext(new URLSearchParams(window.location.search).get("next")) ?? "/";
}

/**
 * Sign-in page: passkey first when one is registered, password always. Nothing else of ADBoard is loaded
 * here, and a browser that is already signed in (or a direct visit from the ADBoard computer) goes straight on.
 */
export function LoginPage() {
  const [state, setState] = useState<State>({ kind: "checking" });

  useEffect(() => {
    let cancelled = false;
    fetchAgentSession()
      .then((session) => {
        if (cancelled) return;
        const setup = setupTokenFrom(window.location.search);
        if (!session || !session.authRequired) {
          setState(session?.proxyBlocked ? { kind: "blocked" } : { kind: "open" });
        } else if (setup) {
          // A one-time link from an admin: choose a password, even in a browser that is signed in as someone else.
          setState({ kind: "setup", token: setup });
        } else if (session.authenticated) {
          window.location.replace(destination());
        } else {
          setState({ kind: "form", passkeyAvailable: Boolean(session.passkeyAvailable), singleAccount: session.singleAccount !== false });
        }
      })
      .catch(() => {
        if (!cancelled) setState({ kind: "open" });
      });
    return () => {
      cancelled = true;
    };
  }, []);

  if (state.kind === "checking") {
    return (
      <Screen>
        <p className="text-xs text-[var(--pc-muted)]">Connecting…</p>
      </Screen>
    );
  }
  if (state.kind === "blocked") return <ProxyBlocked />;
  if (state.kind === "open") {
    return (
      <Screen>
        <Card title="No sign-in needed">
          <p className="text-sm leading-relaxed text-[var(--pc-muted)]">
            No password is set on this ADBoard, so there is nothing to sign in to.
          </p>
          <Link href="/" className="inline-flex h-11 items-center justify-center rounded-xl bg-[var(--pc-accent-fill)] text-white">
            Open ADBoard
          </Link>
        </Card>
      </Screen>
    );
  }
  if (state.kind === "setup") return <SetupForm token={state.token} />;
  return (
    <SignInForm
      passkeyAvailable={state.passkeyAvailable}
      singleAccount={state.singleAccount}
      onSignedIn={() => window.location.replace(destination())}
    />
  );
}

/** The page behind a one-time setup link: the person chooses their own password and is signed in. */
function SetupForm({ token }: { token: string }) {
  const [password, setPassword] = useState("");
  const [confirm, setConfirm] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [challenge, setChallenge] = useState<string | null>(null);
  const problem = passwordProblem(password, confirm);
  if (challenge) {
    // The new password is saved. Going back means signing in with it.
    return <CodeForm challenge={challenge} onSignedIn={() => window.location.replace("/")} onBack={() => window.location.replace("/login/")} />;
  }
  return (
    <Screen>
      <Card title="Choose your password">
        <p className="text-sm leading-relaxed text-[var(--pc-muted)]">
          An admin made you an ADBoard account. Choose a password to finish; this link works once.
        </p>
        <form
          className="flex flex-col gap-3"
          data-setup-form
          onSubmit={(event) => {
            event.preventDefault();
            if (problem || busy) {
              setError(problem);
              return;
            }
            setBusy(true);
            setError(null);
            signInWithSetupLink(token, password)
              .then((answer) => ("challenge" in answer ? setChallenge(answer.challenge) : window.location.replace("/")))
              .catch((err: unknown) => {
                setError(err instanceof Error ? err.message : "Could not save the password.");
                setBusy(false);
              });
          }}
        >
          <Field id="adboard-setup-password" label="New password">
            <input
              id="adboard-setup-password"
              type="password"
              autoComplete="new-password"
              autoFocus
              value={password}
              onChange={(event) => setPassword(event.target.value)}
              className={inputClass}
            />
          </Field>
          <Field id="adboard-setup-confirm" label="Confirm password">
            <input
              id="adboard-setup-confirm"
              type="password"
              autoComplete="new-password"
              value={confirm}
              onChange={(event) => setConfirm(event.target.value)}
              className={inputClass}
            />
          </Field>
          <p className="text-xs text-[var(--pc-muted)]">At least {MIN_PASSWORD} characters.</p>
          {error && (
            <p role="alert" className="text-sm text-[var(--pc-warn)]">
              {error}
            </p>
          )}
          <Button type="submit" disabled={busy} className={primaryClass}>
            {busy ? "Saving…" : "Save and sign in"}
          </Button>
        </form>
      </Card>
    </Screen>
  );
}

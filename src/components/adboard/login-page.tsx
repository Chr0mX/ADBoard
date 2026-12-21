"use client";

import Link from "next/link";
import { useEffect, useState } from "react";
import { fetchAgentSession } from "@/lib/api/auth";
import { safeNext } from "@/lib/api/next-url";
import { Card, ProxyBlocked, Screen, SignInForm } from "@/components/adboard/sign-in-gate";

type State =
  | { kind: "checking" }
  | { kind: "form"; passkeyAvailable: boolean }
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
        if (!session || !session.authRequired) {
          setState(session?.proxyBlocked ? { kind: "blocked" } : { kind: "open" });
        } else if (session.authenticated) {
          window.location.replace(destination());
        } else {
          setState({ kind: "form", passkeyAvailable: Boolean(session.passkeyAvailable) });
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
  return <SignInForm passkeyAvailable={state.passkeyAvailable} onSignedIn={() => window.location.replace(destination())} />;
}

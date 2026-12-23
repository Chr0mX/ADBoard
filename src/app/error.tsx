"use client";

import { useEffect } from "react";

/**
 * Shown when a page or one of its layouts throws while rendering (the desktop UI, the phone app, the login page).
 * Without it the whole tree unmounts and the person is left with a blank screen. Macros keep running on the agent
 * whatever the page does, so the message says so and offers the two ways back.
 */
export default function Error({
  error,
  retry,
  reset,
}: {
  error: Error & { digest?: string };
  retry?: () => void;
  reset?: () => void;
}) {
  useEffect(() => {
    console.error("ADBoard page error:", error);
  }, [error]);
  const again = retry ?? reset;
  return (
    <main role="alert" className="grid min-h-dvh place-items-center bg-[var(--pc-paper)] p-6 text-center text-[var(--pc-ink)]">
      <div className="flex w-full max-w-sm flex-col gap-3">
        <h1 className="t-heading">Something went wrong</h1>
        <p className="text-sm leading-relaxed text-[var(--pc-muted)]">
          This page hit an error. Macros that were running keep going on the ADBoard computer. Reload to see them
          again.
        </p>
        <div className="flex flex-wrap justify-center gap-2">
          {again && (
            <button type="button" className="pc-toggle pc-toggle-md px-4" onClick={() => again()}>
              Try again
            </button>
          )}
          <button type="button" className="pc-toggle pc-toggle-md px-4" onClick={() => window.location.reload()}>
            Reload
          </button>
        </div>
      </div>
    </main>
  );
}

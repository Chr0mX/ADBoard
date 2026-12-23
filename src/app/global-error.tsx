"use client";

import { useEffect } from "react";

/**
 * The last resort when the root layout itself throws. It replaces the whole document, so it carries its own
 * `<html>`, `<body>` and inline colours (no stylesheet is loaded here).
 */
export default function GlobalError({
  error,
  retry,
  reset,
}: {
  error: Error & { digest?: string };
  retry?: () => void;
  reset?: () => void;
}) {
  useEffect(() => {
    console.error("ADBoard fatal error:", error);
  }, [error]);
  const again = retry ?? reset;
  const button = {
    minHeight: 44,
    padding: "0 16px",
    borderRadius: 12,
    border: "1px solid #2f3e4a",
    background: "#1a242e",
    color: "#e8eef2",
    font: "inherit",
    cursor: "pointer",
  } as const;
  return (
    <html lang="en">
      <body style={{ margin: 0, background: "#0e141b", color: "#e8eef2", font: "16px system-ui, sans-serif" }}>
        <main role="alert" style={{ minHeight: "100dvh", display: "grid", placeItems: "center", padding: 24, textAlign: "center" }}>
          <div style={{ maxWidth: 380 }}>
            <h1 style={{ fontSize: 18, margin: "0 0 8px" }}>Something went wrong</h1>
            <p style={{ color: "#9aadb8", fontSize: 14, lineHeight: 1.5, margin: "0 0 16px" }}>
              ADBoard could not draw this page. Macros that were running keep going on the ADBoard computer.
            </p>
            <div style={{ display: "flex", gap: 8, justifyContent: "center", flexWrap: "wrap" }}>
              {again && (
                <button type="button" style={button} onClick={() => again()}>
                  Try again
                </button>
              )}
              <button type="button" style={button} onClick={() => window.location.reload()}>
                Reload
              </button>
            </div>
          </div>
        </main>
      </body>
    </html>
  );
}

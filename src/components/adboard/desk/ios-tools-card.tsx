"use client";

import { useCallback, useEffect, useState } from "react";
import { NO_AGENT, hasAgent } from "@/lib/events/client";
import { getIosTools, startIosToolDownload } from "@/lib/devices/ios-tools-client";
import { downloadFor, progressText, type IosToolsStatus } from "@/lib/devices/ios-tools";

/**
 * What an iPhone needs on this computer, and a button to download the parts ADBoard can fetch.
 * Things only a person can do (Apple's USB driver, Python) show their step instead of a button.
 */
/** `bare`: no card frame or title (the desktop Settings pane supplies its own). */
export function IosToolsCard({ bare = false }: { bare?: boolean } = {}) {
  const agent = hasAgent();
  const [status, setStatus] = useState<IosToolsStatus | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      setStatus(await getIosTools());
      setError(null);
    } catch (e) {
      setError(e instanceof Error ? e.message : "ADBoard is not reachable");
    }
  }, []);

  const running = status?.download?.state === "running";
  useEffect(() => {
    if (!agent) return;
    const first = setTimeout(() => void load(), 0);
    // Quick while a download runs, slow otherwise (the doctor also runs `python --version`).
    const timer = setInterval(() => {
      if (document.visibilityState === "visible") void load();
    }, running ? 1000 : 15_000);
    return () => {
      clearTimeout(first);
      clearInterval(timer);
    };
  }, [agent, load, running]);

  async function download(tool: string) {
    try {
      await startIosToolDownload(tool);
      await load();
    } catch (e) {
      setError(e instanceof Error ? e.message : "Could not start the download");
    }
  }

  return (
    <section
      className={bare ? "@container flex min-w-0 flex-col gap-3" : "@container flex min-w-0 flex-col gap-3 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)] p-4"}
      data-settings-ios-tools
    >
      <h3 className={bare ? "sr-only" : "t-heading text-[var(--pc-ink)]"}>iPhone tools</h3>
      <p className="text-xs text-[var(--pc-muted)]">
        iPhones connect over USB and are controlled through WebDriverAgent. These are the tools ADBoard needs on this computer. Android phones do not use them.
      </p>
      {!agent && <p className="text-xs text-[var(--pc-muted)]">{NO_AGENT}.</p>}
      {agent && !status && <p className="text-xs text-[var(--pc-muted)]">{error ?? "Checking…"}</p>}
      {agent && status && error && <p className="text-xs text-[var(--pc-warn)]">{error}</p>}

      {status && (
        <ul className="flex flex-col divide-y divide-[var(--pc-line)]" data-ios-tools-list>
          {status.checks.map((check) => {
            const job = downloadFor(status, check.id);
            const busy = job?.state === "running";
            return (
              <li key={check.id} className="flex flex-col gap-1 py-2 @md:flex-row @md:items-center @md:justify-between" data-ios-tool={check.id} data-ok={check.ok}>
                <span className="flex min-w-0 flex-col">
                  <span className="flex items-center gap-2 text-sm text-[var(--pc-ink)]">
                    <span
                      className={`inline-block size-2 shrink-0 rounded-full ${check.ok ? "bg-[var(--pc-signal)]" : "bg-[var(--pc-warn)]"}`}
                      aria-hidden
                    />
                    {check.label}
                    <span className="sr-only">{check.ok ? "ready" : "missing"}</span>
                  </span>
                  <span className="break-words text-meta text-[var(--pc-muted)]">{check.detail}</span>
                  {job && (
                    <span
                      className={`text-meta ${job.state === "error" ? "text-[var(--pc-warn)]" : "text-[var(--pc-muted)]"}`}
                      role={job.state === "error" ? "alert" : "status"}
                      data-ios-tool-job={job.state}
                    >
                      {job.message}
                      {busy && progressText(job) ? ` · ${progressText(job)}` : ""}
                    </span>
                  )}
                </span>
                {!check.ok && check.action === "download" && (
                  <button
                    type="button"
                    className="pc-toggle pc-toggle-sm shrink-0"
                    aria-label={`${busy ? "Downloading…" : job?.state === "error" ? "Try again" : "Download"} ${check.label}`}
                    disabled={running}
                    onClick={() => void download(check.id)}
                    data-ios-tool-download={check.id}
                  >
                    {busy ? "Downloading…" : job?.state === "error" ? "Try again" : "Download"}
                  </button>
                )}
              </li>
            );
          })}
        </ul>
      )}
      {status && (
        <p className="text-meta text-[var(--pc-muted)]">
          Downloaded tools are kept in <span className="break-all font-mono">{status.folder}</span>.
        </p>
      )}
    </section>
  );
}

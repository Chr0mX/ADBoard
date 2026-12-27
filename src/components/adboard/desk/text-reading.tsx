"use client";

import { useState } from "react";
import { NoteLine, type Note } from "@/components/adboard/desk/notification-channels";
import { NO_AGENT, hasAgent } from "@/lib/events/client";
import { useAgentSessionInfo } from "@/components/adboard/sign-in-gate";
import { chooseOcrEngine, useOcrStatus, type OcrEngineId } from "@/lib/macro/ocr";
import { cn } from "@/lib/utils";

const ENGINES: Record<OcrEngineId, { name: string; about: string }> = {
  ocrs: { name: "ocrs (built in)", about: "Latin letters, digits and punctuation. Does not say how sure it is." },
  paddle: { name: "PaddleOCR", about: "Also Chinese, Japanese, accents and stylised letters. Says how sure it is, so a step's Lowest confidence works." },
};

/** Settings → Text reading: the engine that reads text on phone screens, and whether it can. */
export function TextReadingBody() {
  const status = useOcrStatus({ fresh: true });
  const [note, setNote] = useState<Note | null>(null);
  const [busy, setBusy] = useState(false);
  const { isGlobalAdmin } = useAgentSessionInfo();
  if (!status?.engines) {
    return <p className="text-xs text-[var(--pc-muted)]">{!hasAgent() ? `${NO_AGENT}.` : status ? "This ADBoard has only its built-in text engine. Update it to choose another." : "Loading…"}</p>;
  }
  const choose = async (id: OcrEngineId) => {
    setBusy(true);
    const problem = await chooseOcrEngine(id);
    setNote(problem ? { ok: false, text: problem } : { ok: true, text: `${ENGINES[id].name} reads the screens now.` });
    setBusy(false);
  };
  return (
    <div className="flex flex-col gap-2" data-text-reading={status.available ? "ready" : "unavailable"}>
      <p className="text-xs text-[var(--pc-muted)]">Macros and AI clients read text from a phone&apos;s picture on this computer. Nothing is sent anywhere.</p>
      <fieldset className="flex flex-col divide-y divide-[var(--pc-line)] border-y border-[var(--pc-line)]" disabled={busy || status.locked || !isGlobalAdmin}>
        <legend className="sr-only">Text engine</legend>
        {status.engines.map((engine) => {
          const known = ENGINES[engine.id];
          return (
            <label key={engine.id} className={cn("flex min-h-11 items-start gap-3 py-2", engine.installed ? "cursor-pointer" : "cursor-default")} data-text-engine={engine.id} data-installed={engine.installed}>
              <input
                type="radio"
                name="text-engine"
                className="mt-1 size-4 shrink-0 accent-[var(--pc-accent)]"
                checked={status.chosen === engine.id}
                disabled={!engine.installed}
                onChange={() => void choose(engine.id)}
              />
              <span className="flex min-w-0 flex-col gap-0.5">
                <span className="text-sm text-[var(--pc-ink)]">
                  {known?.name ?? engine.id}
                  {!engine.installed && <span className="ml-2 text-meta text-[var(--pc-muted)]">Not installed</span>}
                </span>
                <span className="text-meta text-[var(--pc-muted)]">{known?.about ?? (engine.confidence ? "Says how sure it is." : "Does not say how sure it is.")}</span>
                {!engine.installed && engine.install && <span className="text-meta text-[var(--pc-ink)]">{engine.install}</span>}
              </span>
            </label>
          );
        })}
      </fieldset>
      <NoteLine note={note} />
      {!isGlobalAdmin && <p className="text-meta text-[var(--pc-muted)]">Only a Global Admin can change the engine.</p>}
      {status.locked && <p className="text-meta text-[var(--pc-muted)]">Chosen by ADBOARD_OCR_ENGINE on ADBoard&apos;s computer, so it cannot be changed here.</p>}
      {status.detail && <p className={cn("text-xs", status.available ? "text-[var(--pc-muted)]" : "text-[var(--pc-warn)]")}>{status.available ? `Now: ${status.detail}.` : status.detail}</p>}
      <p className="text-meta text-[var(--pc-muted)]">Phones on another ADBoard agent are read there, with that computer&apos;s own engine.</p>
    </div>
  );
}

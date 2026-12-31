"use client";

import { useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { SwitchRow } from "@/components/ui/switch";
import { CLIPBOARD_SYNC_KEY } from "@/hooks/use-clipboard-sync";
import { firstError } from "@/hooks/use-scrcpy-options";
import { useStoredFlag } from "@/hooks/use-stored-flag";
import { agentWsProtocols } from "@/lib/api/auth";
import { eventsWsUrlAsync, postClipboard, pullClipboard } from "@/lib/scrcpy/client";

/** Text to and from the target phones. It holds a socket for what the phone copies, so mount it once per place. */
export function ClipboardFields({
  targetIds,
  serial,
  disabled,
  start = false,
  setNote,
}: {
  targetIds: string[];
  serial: string | null;
  disabled?: boolean;
  /** Fills a narrow column. Otherwise one row, on wide screens only. */
  start?: boolean;
  setNote: (note: string) => void;
}) {
  const [clip, setClip] = useState("");
  useEffect(() => {
    if (!serial) return;
    let closed = false;
    let socket: WebSocket | null = null;
    const connect = () => {
      if (closed) return;
      void eventsWsUrlAsync()
        .then((url) => {
          if (closed) return;
          socket = new WebSocket(url, agentWsProtocols());
          socket.onmessage = (event) => {
            try {
              const msg = JSON.parse(String(event.data)) as {
                type?: string;
                serial?: string;
                text?: string;
              };
              if (
                msg.type === "clipboard" &&
                msg.serial === serial &&
                typeof msg.text === "string"
              ) {
                setClip(msg.text);
              }
            } catch {
              // ignore
            }
          };
          socket.onclose = () => {
            if (!closed) setTimeout(connect, 2000);
          };
        })
        .catch(() => {
          if (!closed) setTimeout(connect, 2000);
        });
    };
    connect();
    return () => {
      closed = true;
      socket?.close();
    };
  }, [serial]);

  const sendToPhone = async (paste: boolean) => {
    let text = clip;
    if (!text && navigator.clipboard?.readText) {
      try {
        text = await navigator.clipboard.readText();
        setClip(text);
      } catch {
        text = "";
      }
    }
    if (!text) {
      setNote("Type the text to send, or allow clipboard read.");
      return;
    }
    try {
      const result = await postClipboard(targetIds, text, paste);
      const error = firstError(result.results);
      setNote(error || (paste ? "Pasted on the phone." : "Copied to the phone clipboard."));
    } catch (err) {
      setNote(err instanceof Error ? err.message : "Clipboard send failed");
    }
  };

  const takeFromPhone = async () => {
    const id = targetIds[0];
    if (!id) return;
    try {
      const result = await pullClipboard([id]);
      const row = result.results[0];
      if (!row?.ok) {
        setNote(row?.error || "Could not read the phone clipboard.");
        return;
      }
      const text = row.output ?? "";
      setClip(text);
      if (navigator.clipboard?.writeText) {
        try {
          await navigator.clipboard.writeText(text);
        } catch {
          // The field still holds the text when the page is not a secure context.
        }
      }
      setNote(text ? "Copied from the phone." : "Phone clipboard is empty.");
    } catch (err) {
      setNote(err instanceof Error ? err.message : "Clipboard read failed");
    }
  };

  return (
    <div className={start ? "grid w-full grid-cols-2 gap-1.5 [&>input]:col-span-2 [&>input]:min-w-0" : "max-lg:hidden lg:flex lg:w-full lg:items-center lg:gap-1.5"}>
      <input
        aria-label="Clipboard"
        data-scrcpy-clipboard
        value={clip}
        disabled={disabled}
        placeholder="Clipboard"
        onChange={(event) => setClip(event.target.value)}
        className="h-11 min-w-[8rem] flex-1 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)]/70 px-3 text-xs text-[var(--pc-ink)] outline-none placeholder:text-[var(--pc-muted)]"
      />
      <Button
        type="button"
        variant="ghost"
        disabled={disabled}
        data-scrcpy-to-phone
        onClick={() => void sendToPhone(true)}
        className="h-11 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)] px-3 text-xs"
      >
        To phone
      </Button>
      <Button
        type="button"
        variant="ghost"
        disabled={disabled}
        data-scrcpy-from-phone
        onClick={() => void takeFromPhone()}
        className="h-11 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)] px-3 text-xs"
      >
        From phone
      </Button>
    </div>
  );
}

export function ClipboardSyncRow() {
  const [clipboardSync, setClipboardSync] = useStoredFlag(CLIPBOARD_SYNC_KEY, false);
  return (
    <div className="w-full" data-scrcpy-clipboard-sync-row>
      <SwitchRow
        label="Sync clipboard"
        description="Phone copies land on this PC; Ctrl/Cmd+V pastes this PC's clipboard on the target phones"
        checked={clipboardSync}
        onChange={(event) => setClipboardSync(event.target.checked)}
        data-scrcpy-clipboard-sync
      />
    </div>
  );
}

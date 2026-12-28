"use client";

import { useEffect, useRef, useState } from "react";
import { Check, Minus } from "lucide-react";
import { EXCLUDED, INCLUDED, REPLACE_PHRASE, partLabel, partText, readInstanceFile, type InstanceFile, type RestorePart } from "@/lib/instance-core";
import { exportInstance, previewInstance, restoreInstance, type RestoreMode } from "@/lib/instance";
import { ModalFrame } from "@/components/adboard/desk/access-ui";
import { PrimaryButton } from "@/components/adboard/desk/bits";
import { refreshStorageInfo } from "@/components/adboard/desk/data-storage";
import { Segmented } from "@/components/adboard/macros/fields";

const muted = "text-xs text-[var(--pc-muted)]";
const message = (error: unknown) => (error instanceof Error ? error.message : "That did not work");

/** What is in the file and what is not, side by side. */
function Checklist() {
  const list = (title: string, items: readonly string[], inside: boolean) => (
    <div className="flex min-w-0 flex-col gap-1.5" data-backup-list={inside ? "included" : "excluded"}>
      <h3 className="text-sm font-medium text-[var(--pc-ink)]">{title}</h3>
      <ul className="flex flex-col gap-1.5">
        {items.map((item) => (
          <li key={item} className="flex gap-2 text-xs text-[var(--pc-ink)]">
            {inside ? <Check className="mt-0.5 size-3.5 shrink-0 text-[var(--pc-signal)]" aria-hidden /> : <Minus className="mt-0.5 size-3.5 shrink-0 text-[var(--pc-muted)]" aria-hidden />}
            {item}
          </li>
        ))}
      </ul>
    </div>
  );
  return (
    <div className="flex flex-col gap-3">
      <div className="grid gap-4 sm:grid-cols-2">
        {list("In the file", INCLUDED, true)}
        {list("Not in the file", EXCLUDED, false)}
      </div>
      <p className={muted}>Shell Automation variables and scripts are in it exactly as you wrote them. If one holds a password, so does the file.</p>
    </div>
  );
}

function Restore({ name, file, onClose, onDone }: { name: string; file: InstanceFile; onClose: () => void; onDone: (text: string, ok: boolean) => void }) {
  const [mode, setMode] = useState<RestoreMode>("merge");
  const [parts, setParts] = useState<{ mode: RestoreMode; list: RestorePart[] } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [typed, setTyped] = useState("");
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    let live = true;
    previewInstance(file, mode).then(
      (list) => live && setParts({ mode, list }),
      (failed: unknown) => live && setError(message(failed)),
    );
    return () => {
      live = false;
    };
  }, [file, mode]);
  const current = parts?.mode === mode ? parts.list : null;
  const confirmed = mode === "merge" || typed.trim().toUpperCase() === REPLACE_PHRASE;

  const restore = async () => {
    setBusy(true);
    setError(null);
    try {
      const { backup, failed } = await restoreInstance(file, mode);
      onDone(`${failed.length ? `Restored ${name}, except: ${failed.join("; ")}.` : `Restored ${name}.`} The data from before is in ${backup}.`, failed.length === 0);
    } catch (failed) {
      setError(message(failed));
      setBusy(false);
    }
  };

  const made = new Date(file.exportedAt);
  return (
    <ModalFrame
      title="Restore a full backup"
      onClose={onClose}
      wide
      footer={
        <>
          <button type="button" className="pc-toggle pc-toggle-md" onClick={onClose} disabled={busy}>
            Cancel
          </button>
          <PrimaryButton disabled={busy || !current || !confirmed} onClick={() => void restore()}>
            <span data-backup-restore>{busy ? "Restoring…" : mode === "merge" ? "Add to this ADBoard" : "Replace everything"}</span>
          </PrimaryButton>
        </>
      }
    >
      <p className="text-sm text-[var(--pc-ink)]">
        <span className="break-all font-mono">{name}</span>
        {Number.isNaN(made.getTime()) ? "" : `, made ${made.toLocaleString([], { dateStyle: "medium", timeStyle: "short" })}`}
      </p>
      <Segmented
        label="What to do with it"
        name="restore-mode"
        value={mode}
        onChange={(next) => {
          setError(null);
          setMode(next);
        }}
        options={[
          { id: "merge", label: "Add", hint: "Adds what is missing. What is here stays as it is" },
          { id: "replace", label: "Replace", hint: "Makes this ADBoard like the backup. What is only here goes" },
        ]}
      />
      {error && (
        <p role="alert" className="rounded-lg bg-[var(--pc-warn-soft)] px-2 py-1.5 text-xs text-[var(--pc-warn)]" data-backup-error>
          {error}
        </p>
      )}
      {!current && !error && <p className={muted}>Checking the file…</p>}
      {current && (
        <dl className="grid grid-cols-[minmax(0,1fr)_auto] gap-x-4 gap-y-1 border-y border-[var(--pc-line)] py-2 text-xs" data-backup-parts={mode}>
          {current.map((part) => (
            <div key={part.id} className="contents" data-backup-part={part.id}>
              <dt className="text-[var(--pc-ink)]">{partLabel(part.id)}</dt>
              <dd className="text-right text-[var(--pc-muted)]">{partText(part)}</dd>
              {part.notes?.map((note) => (
                <p key={note} className="col-span-2 text-meta text-[var(--pc-warn)]">
                  {note}
                </p>
              ))}
            </div>
          ))}
        </dl>
      )}
      <details>
        <summary className="cursor-pointer text-xs text-[var(--pc-ink)]">What a full backup holds, and what it does not</summary>
        <div className="mt-2">
          <Checklist />
        </div>
      </details>
      <p className={muted}>The data folder is backed up first, to backups/backup-(date). Accounts and access stay as they are here.</p>
      {mode === "replace" && (
        <label className="flex flex-col gap-1 text-sm text-[var(--pc-ink)]">
          <span>
            Type <span className="font-mono font-medium">{REPLACE_PHRASE}</span> to replace the macros, scripts and settings of this ADBoard
          </span>
          <input
            value={typed}
            autoComplete="off"
            spellCheck={false}
            onChange={(event) => setTyped(event.target.value)}
            className="h-11 min-h-11 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-paper)] px-2 text-xs text-[var(--pc-ink)]"
            data-backup-phrase
          />
        </label>
      )}
    </ModalFrame>
  );
}

/** Storage: the library and this ADBoard's settings in one file, without secrets. */
export function FullBackup() {
  const [exporting, setExporting] = useState(false);
  const [restoring, setRestoring] = useState<{ name: string; file: InstanceFile } | null>(null);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<{ ok: boolean; text: string } | null>(null);
  const fileRef = useRef<HTMLInputElement>(null);

  const save = async () => {
    setBusy(true);
    try {
      if (await exportInstance()) setNotice({ ok: true, text: "Exported. Keep the file somewhere other than the ADBoard computer." });
      setExporting(false);
    } catch (error) {
      setNotice({ ok: false, text: message(error) });
      setExporting(false);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="flex flex-col gap-2 border-t border-[var(--pc-line)] pt-3" data-full-backup>
      <h4 className="text-sm font-medium text-[var(--pc-ink)]">Full backup</h4>
      <p className="text-sm text-[var(--pc-muted)]">The library and this ADBoard&apos;s settings in one file, to keep or to set up another computer. Passwords, tokens and access are never in it.</p>
      <div className="flex flex-wrap gap-2">
        <button type="button" className="pc-toggle pc-toggle-md" onClick={() => setExporting(true)} data-backup-export>
          Export full backup…
        </button>
        <button type="button" className="pc-toggle pc-toggle-md" onClick={() => fileRef.current?.click()} data-backup-open>
          Restore full backup…
        </button>
        <input
          ref={fileRef}
          type="file"
          accept="application/json,.json"
          // The button beside it opens this one.
          hidden
          data-backup-input
          onChange={(event) => {
            const file = event.target.files?.[0];
            event.target.value = "";
            if (!file) return;
            setNotice(null);
            file
              .text()
              .then((text) => setRestoring({ name: file.name, file: readInstanceFile(text) }))
              .catch((error: unknown) => setNotice({ ok: false, text: `${file.name}: ${message(error)}` }));
          }}
        />
      </div>
      {notice && (
        <p role="status" className={notice.ok ? "text-xs text-[var(--pc-signal)]" : "text-xs text-[var(--pc-warn)]"} data-backup-notice>
          {notice.text}
        </p>
      )}
      {exporting && (
        <ModalFrame
          title="Export a full backup"
          onClose={() => setExporting(false)}
          wide
          footer={
            <>
              <button type="button" className="pc-toggle pc-toggle-md" onClick={() => setExporting(false)}>
                Cancel
              </button>
              <PrimaryButton disabled={busy} onClick={() => void save()}>
                <span data-backup-save>Export</span>
              </PrimaryButton>
            </>
          }
        >
          <Checklist />
        </ModalFrame>
      )}
      {restoring && (
        <Restore
          name={restoring.name}
          file={restoring.file}
          onClose={() => setRestoring(null)}
          onDone={(text, ok) => {
            setRestoring(null);
            setNotice({ ok, text });
            void refreshStorageInfo();
          }}
        />
      )}
    </div>
  );
}

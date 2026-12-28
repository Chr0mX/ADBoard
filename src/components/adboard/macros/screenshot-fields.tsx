"use client";

import { useEffect, useRef, useState } from "react";
import { Switch } from "@/components/ui/switch";
import { useDeskOptional } from "@/components/adboard/desk/desk-context";
import { GhostButton, NumField } from "@/components/adboard/macros/fields";
import { fieldClass } from "@/components/adboard/macros/text-step";
import { fetchNotifications, hasAgent } from "@/lib/events/client";
import type { Device } from "@/lib/devices/types";
import { DEFAULT_TAG, MAX_CAPTION, MAX_SUBFOLDER, MAX_TAG, SHOT_WORDS, insertWord, previewPath, subfolderProblem, timeWords, type ScreenshotAction } from "@/lib/macro/screenshot";

const labelClass = "flex min-w-0 flex-col gap-1 text-xs text-[var(--pc-muted)]";
const switchRow = "flex min-h-9 cursor-pointer items-center justify-between gap-2 text-xs text-[var(--pc-ink)]";

/** Example values: the phone shown, when there is one. */
export function exampleWords(device: Device | null, macroName: string, stepName: string, saved: string[], at: Date): Record<string, string> {
  return {
    ...Object.fromEntries(saved.map((name) => [name, name])),
    model: device?.model.replace(/^SM /, "SM-") ?? "SM-S921B",
    device: device?.name ?? "My phone",
    macro: macroName,
    step: stepName,
    ...timeWords(at),
  };
}

/** The settings of a "Save a screenshot" action. */
export function ScreenshotFields({
  action,
  saved,
  looks,
  device,
  macroName,
  stepName,
  onChange,
}: {
  action: ScreenshotAction;
  /** Names of values earlier steps save. */
  saved: string[];
  /** This step has just looked at the screen, so there is a picture to reuse. */
  looks: boolean;
  device: Device | null;
  macroName: string;
  stepName: string;
  onChange: (action: ScreenshotAction) => void;
}) {
  const desk = useDeskOptional();
  const tagRef = useRef<HTMLInputElement>(null);
  const [now] = useState(() => new Date());
  const [discord, setDiscord] = useState<"unset" | "off" | "on" | null>(null);
  const send = action.sendToDiscord;
  useEffect(() => {
    if (!send || !hasAgent()) return;
    let live = true;
    // Only whether it is set and on: the address never comes to a browser.
    fetchNotifications().then((s) => live && setDiscord(!s.webhookSet ? "unset" : s.enabled ? "on" : "off"), () => {});
    return () => {
      live = false;
    };
  }, [send]);
  const set = (change: Partial<ScreenshotAction>) => onChange({ ...action, ...change });
  const folderProblem = subfolderProblem(action.subfolder);
  const words = exampleWords(device, macroName, stepName, saved, now);

  const add = (name: string) => {
    const input = tagRef.current;
    const end = action.tag.length;
    const next = insertWord(action.tag, name, input?.selectionStart ?? end, input?.selectionEnd ?? end, MAX_TAG);
    if (!next) return;
    set({ tag: next.text });
    requestAnimationFrame(() => {
      input?.focus();
      input?.setSelectionRange(next.at, next.at);
    });
  };

  return (
    <div className="flex flex-col gap-2" data-flow-screenshot>
      <label className={labelClass}>
        File name
        <input ref={tagRef} value={action.tag} maxLength={MAX_TAG} placeholder={DEFAULT_TAG} spellCheck={false} onChange={(event) => set({ tag: event.target.value })} className={fieldClass} data-shot-tag />
      </label>
      <div className="flex flex-wrap gap-1" role="group" aria-label="Add to the file name">
        {[...SHOT_WORDS, ...saved.filter((name) => !(SHOT_WORDS as readonly string[]).includes(name))].map((name) => (
          <GhostButton key={name} onClick={() => add(name)} aria-label={`Add {${name}} to the file name`} className="font-mono" data-shot-word={name}>
            {`{${name}}`}
          </GhostButton>
        ))}
      </div>
      <label className={labelClass}>
        Folder (optional)
        <input
          value={action.subfolder}
          maxLength={MAX_SUBFOLDER}
          placeholder="{macro}/{date}"
          spellCheck={false}
          aria-invalid={Boolean(folderProblem)}
          onChange={(event) => set({ subfolder: event.target.value })}
          className={fieldClass}
          data-shot-subfolder
        />
        {folderProblem && <span className="text-meta leading-snug text-[var(--pc-warn)]">{folderProblem}</span>}
      </label>
      <p className="text-meta leading-snug text-[var(--pc-muted)]">
        Saved in Files, for example as{" "}
        <span className="break-all font-mono text-[var(--pc-ink)]" data-shot-preview>
          {previewPath(action, device?.serial ?? "<serial>", words)}
        </span>
        . Characters a file name cannot have become _, and a name that is taken gets _2.
      </p>
      {looks && (
        <label className={switchRow}>
          <span className="flex min-w-0 flex-col">
            Use the picture this step looked at
            <span className="text-meta text-[var(--pc-muted)]">Off takes a new one after it was found.</span>
          </span>
          <Switch checked={action.reuseFrame} onChange={() => set({ reuseFrame: !action.reuseFrame })} aria-label="Use the picture this step looked at" data-shot-reuse />
        </label>
      )}
      <label className={switchRow}>
        Send it to Discord
        <Switch checked={send} onChange={() => set({ sendToDiscord: !send })} aria-label="Send it to Discord" data-shot-send />
      </label>
      {send && (
        <>
          {(discord === "unset" || discord === "off") && (
            <div className="flex flex-wrap items-center gap-2 text-meta leading-snug text-[var(--pc-caution-text)]" data-shot-discord-hint={discord}>
              <span className="min-w-0 flex-1">
                {discord === "unset" ? "Discord is not set up" : "Discord is turned off"} in Settings, Notifications. Until it is, screenshots are only saved.
              </span>
              {desk && <GhostButton onClick={() => desk.open("settings")}>Open Settings</GhostButton>}
            </div>
          )}
          <label className={labelClass}>
            Caption (optional)
            <input value={action.discordCaption} maxLength={MAX_CAPTION} placeholder="{macro} on {device}" onChange={(event) => set({ discordCaption: event.target.value })} className={fieldClass} data-shot-caption />
          </label>
          <NumField
            compact
            label="At most one every"
            suffix="s"
            value={action.discordCooldownSecs}
            min={0}
            max={86_400}
            onChange={(discordCooldownSecs) => set({ discordCooldownSecs })}
            title="For this step, on each phone. ADBoard never sends more than 6 pictures a minute of one phone."
          />
          <label className={switchRow}>
            Send during quiet hours
            <Switch checked={action.ignoreQuietHours} onChange={() => set({ ignoreQuietHours: !action.ignoreQuietHours })} aria-label="Send during quiet hours" data-shot-quiet />
          </label>
        </>
      )}
    </div>
  );
}

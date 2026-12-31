"use client";

import { useId, useState, type ReactNode } from "react";
import { ClipboardFields, ClipboardSyncRow } from "@/components/adboard/clipboard-tools";
import { CustomStreamFields } from "@/components/adboard/custom-stream-fields";
import { useDesk, useSectionAllowed } from "@/components/adboard/desk/desk-context";
import { QuietRepeat } from "@/components/adboard/quiet-repeat";
import { useAgentSessionInfo } from "@/components/adboard/sign-in-gate";
import { ChoiceGroup } from "@/components/ui/choice-group";
import { SettingReset } from "@/components/ui/setting-reset";
import { SwitchRow } from "@/components/ui/switch";
import { useClipboardSyncStatus } from "@/hooks/use-clipboard-sync";
import { usePhoneDisplaySize } from "@/hooks/use-phone-display-size";
import { useQuietMode } from "@/hooks/use-quiet-mode";
import { useScrcpyOptions } from "@/hooks/use-scrcpy-options";
import { useStayAwake } from "@/hooks/use-stay-awake";
import { useStoredString } from "@/hooks/use-stored-flag";
import { canAdminister } from "@/lib/access/access-core";
import { PHONE_DISPLAY_LABEL, PHONE_SIZES, RESET_LABEL, allReport, sizeText, skippedByReason } from "@/lib/devices/display-size";
import { androidPhones, isIphone } from "@/lib/devices/phone-kind";
import type { Device } from "@/lib/devices/types";
import { isVirtualKey } from "@/lib/devices/virtual-display";
import { CUSTOM_DEFAULTS, STREAM_PRESETS, compareWithPhones, edgeText, presetText, type StreamValues } from "@/lib/scrcpy/stream-settings";
import { SETTINGS_CATEGORY_KEY } from "@/lib/ui/settings-categories";
import { HEVC_KEY } from "@/lib/video/hevc";
import { cn } from "@/lib/utils";

const MUTED = "text-meta leading-relaxed text-[var(--pc-muted)]";
const LINK = "rounded text-[var(--pc-ink)] underline underline-offset-2 focus-visible:outline-2 focus-visible:outline-[var(--pc-accent)] pointer-coarse:min-h-11";

/** Which of the controlled phones take stream settings, and why the others do not. */
export function streamTargets(controlled: readonly Device[]) {
  const phones: Device[] = [];
  const skipped: Array<{ name: string; why: string }> = [];
  for (const device of controlled) {
    if (isIphone(device)) skipped.push({ name: device.name, why: "an iPhone has no quality, audio, screen-off or stay-awake setting" });
    else if (isVirtualKey(device.serial)) skipped.push({ name: device.name, why: "a virtual display uses these settings when its video next starts" });
    else if (!canAdminister(device)) skipped.push({ name: device.name, why: "needs Full Admin" });
    else if (device.status !== "online") skipped.push({ name: device.name, why: "offline" });
    else phones.push(device);
  }
  return { phones, skipped };
}

function Card({ title, scope, changesPhones = false, children, ...rest }: { title: string; scope: string; changesPhones?: boolean; children: ReactNode; [data: `data-${string}`]: string }) {
  const id = useId();
  return (
    <section
      {...rest}
      aria-labelledby={id}
      className={cn(
        "min-w-0 overflow-hidden rounded-xl border bg-[var(--pc-panel)]",
        changesPhones ? "border-[color-mix(in_srgb,var(--pc-caution)_60%,var(--pc-line))]" : "border-[var(--pc-line)]",
      )}
    >
      <header
        className={cn(
          "flex flex-wrap items-center justify-between gap-x-3 gap-y-1 border-b px-4 py-3",
          changesPhones
            ? "border-[color-mix(in_srgb,var(--pc-caution)_45%,var(--pc-line))] bg-[color-mix(in_srgb,var(--pc-caution)_14%,transparent)]"
            : "border-[var(--pc-line)]",
        )}
      >
        <h4 id={id} className="t-heading text-[var(--pc-ink)]">
          {title}
        </h4>
        <span className="rounded-md border border-[var(--pc-line)] px-2 py-0.5 text-meta text-[var(--pc-ink)]" data-scope>
          {scope}
        </span>
      </header>
      <div className="flex min-w-0 flex-col gap-4 p-4">{children}</div>
    </section>
  );
}

function Part({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div className="flex min-w-0 flex-col gap-2 border-t border-[var(--pc-line)] pt-4">
      <h5 className="t-label text-[var(--pc-ink)]">{title}</h5>
      {children}
    </div>
  );
}

/** One of several, as a full row: the name, and what it means beside it. */
function Option({ checked, name, detail, disabled, onChoose, ...rest }: { checked: boolean; name: string; detail?: string; disabled?: boolean; onChoose: () => void; [data: `data-${string}`]: string }) {
  return (
    <button
      {...rest}
      type="button"
      role="radio"
      aria-checked={checked}
      disabled={disabled}
      onClick={onChoose}
      className={cn(
        "flex min-h-11 w-full min-w-0 items-center gap-3 rounded-lg border px-3 py-1.5 text-left text-sm text-[var(--pc-ink)] outline-none focus-visible:ring-2 focus-visible:ring-[var(--pc-accent)] disabled:opacity-45",
        checked ? "border-[var(--pc-accent)] bg-[var(--pc-accent-soft)]" : "border-[var(--pc-line)] hover:bg-[var(--pc-accent-soft)]/60",
      )}
    >
      <span aria-hidden className={cn("grid size-4 shrink-0 place-items-center rounded-full border", checked ? "border-[var(--pc-accent)]" : "border-[var(--pc-muted)]")}>
        {checked && <span className="size-2 rounded-full bg-[var(--pc-accent)]" />}
      </span>
      <span className="flex min-w-0 flex-1 flex-wrap items-baseline justify-between gap-x-3">
        <span className="font-medium">{name}</span>
        {detail && <span className="text-meta text-[var(--pc-muted)]">{detail}</span>}
      </span>
    </button>
  );
}

function Note({ children, ...rest }: { children: ReactNode; [data: `data-${string}`]: string }) {
  return (
    <p {...rest} role="status" className="text-xs text-[var(--pc-ink)] empty:hidden [overflow-wrap:anywhere]">
      {children}
    </p>
  );
}

function VideoStreamCard({ phones, skipped, serial }: { phones: Device[]; skipped: Array<{ name: string; why: string }>; serial: string | null }) {
  const disabled = phones.length === 0;
  const { options, apply, note, setNote, audioNote, audioError, defaults } = useScrcpyOptions({ targetIds: phones.map((phone) => phone.id), serial, disabled });
  // Custom was picked, but its values are not applied yet: the phones still stream as before.
  const [customOpen, setCustomOpen] = useState(false);
  const [draft, setDraft] = useState<StreamValues | null>(null);
  // Where the last change was made: its result is said there.
  const [part, setPart] = useState<"preset" | "codec" | "extras">("preset");
  const [hevc, setHevc] = useStoredString(HEVC_KEY);
  const inUse = options.quality === "custom";
  const custom = inUse || customOpen;
  const applied: StreamValues = {
    maxSize: options.maxSize ?? CUSTOM_DEFAULTS.maxSize,
    videoBitRate: options.videoBitRate ?? CUSTOM_DEFAULTS.videoBitRate,
    maxFps: options.maxFps ?? CUSTOM_DEFAULTS.maxFps,
  };
  const preset = STREAM_PRESETS.find((item) => item.id === options.quality);
  const codec = options.codec ?? "h264";
  const change = (where: typeof part, next: typeof options) => {
    setPart(where);
    setNote(null);
    return apply(next);
  };
  const said = (where: typeof part) => <Note data-scrcpy-note={where}>{part === where ? note : null}</Note>;
  const choose = (quality: string) => {
    setCustomOpen(false);
    setDraft(null);
    void change("preset", { ...options, quality });
  };
  const now = preset ? `${preset.label} (${presetText(preset)})` : `Custom (${edgeText(applied.maxSize)}, ${applied.videoBitRate / 1_000_000} Mbps, ${applied.maxFps} FPS)`;
  const compared = compareWithPhones(custom ? (draft ?? applied).maxSize : (preset?.maxSize ?? applied.maxSize), phones);

  return (
    <Card title="Video stream" scope="Stream only · restarts video · per agent" data-stream-card="video">
      <div className="flex flex-col gap-1">
        <p className="text-sm text-[var(--pc-ink)]" data-stream-targets>
          {disabled ? "No phone to change now." : `Changes now: ${phones.map((phone) => `${phone.name} (${sizeText(phone.resolution.width, phone.resolution.height)})`).join(", ")}.`}
        </p>
        {skippedByReason(skipped).map(({ why, names }) => (
          <p key={why} className={MUTED} data-stream-skipped>
            Not {names.join(", ")}: {why}.
          </p>
        ))}
        <p className={MUTED}>
          Each ADBoard computer keeps one set of stream settings. It is sent to the phones named here right away, and used for other phones when their video next starts.
        </p>
      </div>

      <div className="flex min-w-0 flex-col gap-2">
        <h5 className="t-label text-[var(--pc-ink)]">Stream preset</h5>
        {/* Each choice restarts the picture, so the arrows only move: Space or Enter chooses. */}
        <ChoiceGroup label="Stream preset" confirm className="flex flex-col gap-1.5" data-scrcpy-quality={options.quality}>
          {STREAM_PRESETS.map((item) => (
            <Option key={item.id} checked={!custom && options.quality === item.id} name={item.label} detail={presetText(item)} disabled={disabled} onChoose={() => choose(item.id)} data-stream-preset={item.id} />
          ))}
          <Option checked={custom} name="Custom" detail="your own values, sent with Apply" disabled={disabled} onChoose={() => {
              setNote(null);
              setCustomOpen(true);
            }} data-stream-preset="custom" />
        </ChoiceGroup>
        {custom && (
          <CustomStreamFields
            applied={applied}
            inUse={inUse}
            disabled={disabled}
            onDraft={setDraft}
            onDiscard={() => setCustomOpen(false)}
            onApply={async (values) => {
              const took = await change("preset", { ...options, ...values, quality: "custom" });
              if (took) setCustomOpen(false);
              return took;
            }}
          />
        )}
        {compared.map((line) => (
          <p key={line} className="text-xs text-[var(--pc-ink)]" data-stream-compare>
            {line}
          </p>
        ))}
        {said("preset")}
        <p className={MUTED} data-stream-now>
          In use: {now}. A change restarts the video of the phones named above for a moment.
        </p>
        <SettingReset changed={options.quality !== defaults.quality} name="Stream preset" to="Balanced" disabled={disabled} onReset={() => choose(defaults.quality)} />
      </div>

      <Part title="Stream codec">
        <ChoiceGroup label="Stream codec" confirm className="grid gap-1.5 sm:grid-cols-2" data-scrcpy-codec={codec}>
          <Option checked={codec === "h264"} name="H.264" detail="works everywhere" disabled={disabled} onChoose={() => void change("codec", { ...options, codec: "h264" })} data-stream-codec="h264" />
          <Option checked={codec === "h265"} name="H.265" detail="less bandwidth" disabled={disabled} onChoose={() => void change("codec", { ...options, codec: "h265" })} data-stream-codec="h265" />
        </ChoiceGroup>
        <p className={MUTED}>
          H.265 asks the phone&apos;s encoder for H.265 video. If no H.265 picture arrives within 8 seconds, or ffmpeg is missing on the ADBoard computer, ADBoard goes back to H.264 by itself.
        </p>
        {said("codec")}
        <SettingReset changed={codec !== "h264"} name="Stream codec" to="H.264" disabled={disabled} onReset={() => void change("codec", { ...options, codec: "h264" })} />
        <SwitchRow
          label={
            <span className="flex flex-wrap items-center gap-x-2 gap-y-0.5">
              Decode HEVC directly
              <span className="rounded-md border border-[var(--pc-line)] px-1.5 text-meta" data-scope>
                This browser only
              </span>
            </span>
          }
          description="How this browser plays H.265 (HEVC), also from iPhones. Off: the ADBoard computer converts it to H.264 first. Does not change what the phones send. Used when a video next opens; reload the page to use it now."
          checked={hevc !== "off"}
          onChange={(event) => setHevc(event.target.checked ? null : "off")}
          data-stream-hevc
        />
      </Part>

      <Part title="Sound and phone screen">
        <SettingReset inset changed={options.audio !== defaults.audio} name="Audio" to="off" disabled={disabled} onReset={() => void change("extras", { ...options, audio: defaults.audio })}>
          <SwitchRow
            label="Audio"
            description="Plays the phone's sound here, as a second stream. Does not restart the video"
            checked={options.audio}
            disabled={disabled}
            onChange={(event) => void change("extras", { ...options, audio: event.target.checked })}
            data-scrcpy-audio
          />
        </SettingReset>
        <SettingReset
          inset
          changed={options.screenOff !== defaults.screenOff}
          name="Keep phone screen off while mirroring"
          to="off: the phone's own screen stays on"
          disabled={disabled}
          onReset={() => void change("extras", { ...options, screenOff: defaults.screenOff })}
        >
          <SwitchRow
            label="Keep phone screen off while mirroring"
            description="The phone's own screen goes dark; the picture here stays on. Different from Power off and Stay awake"
            checked={options.screenOff}
            disabled={disabled}
            onChange={(event) => void change("extras", { ...options, screenOff: event.target.checked })}
            data-scrcpy-screen
          />
        </SettingReset>
        {said("extras")}
        <Note data-audio-note="">{audioError || audioNote}</Note>
      </Part>
    </Card>
  );
}

function PhoneDisplayCard() {
  const desk = useDesk();
  const [note, setNote] = useState<string | null>(null);
  const { chosen, phones, skipped, ask, dialog } = usePhoneDisplaySize(desk.devices, setNote);
  const [, setCategory] = useStoredString(SETTINGS_CATEGORY_KEY);
  const canMacros = useSectionAllowed("macros");
  const disabled = phones.length === 0;
  const own = PHONE_SIZES[0];
  const openVirtual = () => {
    // The desktop shows one category at a time; the phone app has the card further down the same page.
    setCategory("virtual");
    setTimeout(() => {
      const card = document.querySelector<HTMLElement>("[data-settings-virtual-display]");
      card?.scrollIntoView({ block: "start" });
      card?.querySelector<HTMLElement>("select, input, button")?.focus({ preventScroll: true });
    }, 50);
  };

  return (
    <Card title={PHONE_DISPLAY_LABEL} scope="Changes every online Android phone · wm size / wm density" changesPhones data-stream-card="display">
      {dialog}
      <p className="text-sm text-[var(--pc-ink)]">
        Changes the actual Android display size and density of the phones. Apps and games lay out their buttons by it, and macros match on it. It is not video quality, bandwidth or FPS.
      </p>
      <div className="flex flex-col gap-1" data-display-phones={String(phones.length)}>
        <h5 className="t-label text-[var(--pc-ink)]">Current phones</h5>
        <p className="text-xs text-[var(--pc-ink)]">
          {disabled
            ? "No online Android phone can be changed."
            : `${phones.length} online Android ${phones.length === 1 ? "phone" : "phones"} will change: ${phones.map((phone) => `${phone.name} (${sizeText(phone.resolution.width, phone.resolution.height)})`).join(", ")}.`}
        </p>
        {skippedByReason(skipped).map(({ why, names }) => (
          <p key={why} className={MUTED} data-display-skipped>
            Not changed ({names.length}): {names.join(", ")}, {why}.
          </p>
        ))}
        {!disabled && <p className={MUTED}>These are the sizes ADBoard read last. The density is not listed.</p>}
      </div>
      <div className="flex flex-col gap-2">
        <h5 className="t-label text-[var(--pc-ink)]">Set all of them to</h5>
        <ChoiceGroup label={`${PHONE_DISPLAY_LABEL} of all online Android phones`} confirm className="grid gap-1.5 sm:grid-cols-2" data-display-size={chosen}>
          {PHONE_SIZES.slice(1).map((size) => (
            // Chosen: the last choice made here, while every phone still reports it (one may have been changed elsewhere).
            <Option key={size.id} checked={size.id === chosen && allReport(size, phones)} name={size.label} disabled={disabled} onChoose={() => ask(size.id)} data-display-choice={size.id} />
          ))}
        </ChoiceGroup>
        <p className={MUTED}>ADBoard asks before it changes anything. The phones&apos; streams restart on the new size.</p>
        <button type="button" disabled={disabled} className="pc-toggle pc-toggle-md self-start whitespace-normal" onClick={() => ask(own.id)} data-display-choice={own.id}>
          {RESET_LABEL}
        </button>
      </div>
      <Note data-display-note="">{note}</Note>
      <div className={cn(MUTED, "flex flex-col gap-1 border-t border-[var(--pc-line)] pt-3")}>
        {canMacros && (
          <p>
            Only the phones of one macro, at the density it was made for? Open{" "}
            <button type="button" className={LINK} onClick={() => desk.open("macros")} data-stream-link="macros">
              Macros
            </button>
            , then a macro&apos;s Settings: “Set this macro&apos;s phones to …”.
          </p>
        )}
        <p>
          A separate size without changing the phone&apos;s screen? Use{" "}
          <button type="button" className={LINK} onClick={openVirtual} data-stream-link="virtual">
            Virtual displays
          </button>
          .
        </p>
      </div>
    </Card>
  );
}

function PowerCard({ phones }: { phones: Device[] }) {
  const desk = useDesk();
  const { isGlobalAdmin } = useAgentSessionInfo();
  const stayAwake = useStayAwake(phones);
  const quiet = useQuietMode();
  // One request for every online phone: the agent refuses it when one of them is not this person's to change.
  const mayQuiet = androidPhones(desk.devices).every((phone) => phone.status !== "online" || canAdminister(phone));
  const clearNotes = () => {
    stayAwake.clearNote();
    quiet.clearNote();
  };
  return (
    <Card title="Power and Quiet Mode" scope="Phone power and sound, not video" data-stream-card="power">
      <SwitchRow
        label="Stay awake"
        description={`Keep the phone awake while connected (does not turn the screen off). For ${phones.length > 0 ? phones.map((phone) => phone.name).join(", ") : "the phones Control drives"}`}
        checked={stayAwake.on}
        disabled={stayAwake.busy || !stayAwake.available}
        onChange={(event) => {
          clearNotes();
          stayAwake.setOn(event.target.checked);
        }}
        data-scrcpy-stay-awake
      />
      <SwitchRow
        label="Quiet Mode"
        description={`Every online phone (not just the targets): screen off and sound muted${mayQuiet ? "" : ". Needs Full Admin on every online phone"}`}
        checked={quiet.on}
        disabled={quiet.busy || !quiet.available || !mayQuiet}
        onChange={(event) => {
          clearNotes();
          quiet.toggle(event.target.checked);
        }}
        data-scrcpy-quiet
      />
      {isGlobalAdmin && <QuietRepeat className="flex w-full flex-col items-start gap-1.5 px-2" />}
      <Note data-power-note="">{stayAwake.note || quiet.note}</Note>
    </Card>
  );
}

function ClipboardCard({ phones, serial }: { phones: Device[]; serial: string | null }) {
  const [note, setNote] = useState<string | null>(null);
  const status = useClipboardSyncStatus();
  return (
    <Card title="Clipboard" scope="Text only" data-stream-card="clipboard">
      <ClipboardFields targetIds={phones.map((phone) => phone.id)} serial={serial} disabled={phones.length === 0} setNote={setNote} />
      <ClipboardSyncRow />
      <Note data-clipboard-note="">{note || status}</Note>
    </Card>
  );
}

/**
 * Settings → Stream, on the desktop and in the phone app. The live video and the phones' own display are two cards that say
 * whom they change, because both used to be called "size". `bare`: the desktop pane has its own title.
 */
export function StreamSettings({ bare = false }: { bare?: boolean }) {
  const desk = useDesk();
  const active = desk.activeDevice;
  const { phones, skipped } = streamTargets(active && !desk.targets.some((device) => device.id === active.id) ? [...desk.targets, active] : desk.targets);
  const serial = (phones.find((phone) => phone.id === active?.id) ?? phones[0])?.serial ?? null;
  return (
    <div className="flex min-w-0 flex-col gap-4" data-stream-settings>
      <h3 className={bare ? "sr-only" : "t-heading text-[var(--pc-ink)]"}>Stream</h3>
      <dl className="flex flex-col gap-2 text-xs leading-relaxed text-[var(--pc-muted)]" data-stream-glance>
        <div>
          <dt className="inline font-semibold text-[var(--pc-ink)]">Stream settings</dt>{" "}
          <dd className="inline">control the live video sent to your browser: maximum resolution, bitrate, FPS and codec. Your phones&apos; screens and app layouts do not change.</dd>
        </div>
        <div>
          <dt className="inline font-semibold text-[var(--pc-ink)]">Phone display</dt>{" "}
          <dd className="inline">changes each Android phone&apos;s actual resolution and DPI (wm size / wm density) for apps, games and macro matching.</dd>
        </div>
      </dl>
      <VideoStreamCard phones={phones} skipped={skipped} serial={serial} />
      <PhoneDisplayCard />
      <PowerCard phones={phones} />
      <ClipboardCard phones={phones} serial={serial} />
    </div>
  );
}

"use client";

import { useCallback, useEffect, useState } from "react";
import { SwitchRow } from "@/components/ui/switch";
import { useStoredFlag } from "@/hooks/use-stored-flag";
import { ChannelList, NoteLine, dropdownClass, fieldClass, rowClass, type Note } from "@/components/adboard/desk/notification-channels";
import {
  CATEGORY_LABEL,
  NO_AGENT,
  channelStates,
  fetchNotifications,
  hasAgent,
  saveNotifications,
  type EventCategory,
  type NotificationSettings,
  type NotificationUpdate,
  type NotifyLevel,
  type QuietHours,
} from "@/lib/events/client";
import { alertSoundKey, playAlertSound } from "@/lib/events/alert-sound";
import { cn } from "@/lib/utils";

const LEVELS: Array<{ id: NotifyLevel; label: string }> = [
  { id: "off", label: "Off" },
  { id: "info", label: "Everything" },
  { id: "warning", label: "Warnings and errors" },
  { id: "error", label: "Errors only" },
  { id: "critical", label: "Critical only" },
];

/** What each category sends, in words. */
const CATEGORY_HINT: Partial<Record<EventCategory, string>> = {
  device: "Disconnected, back online, waiting for USB approval",
  macro: "Failed (error), finished or stopped (everything)",
  app: "APK installs, uninstalls, app launch failures",
  scrcpy: "Live screen stopped or recovered",
  health: "Battery hot or low, storage nearly full, live screen stalled",
  adb: "ADB failures and restarts",
  system: "ADBoard started, crashed, lost a computer, automatic actions",
};

const QUIET_ALLOW: Array<{ id: QuietHours["allow"]; label: string }> = [
  { id: "off", label: "Nothing" },
  { id: "critical", label: "Critical only" },
  { id: "error", label: "Errors and critical" },
  { id: "warning", label: "Warnings and up" },
];

/** The notification settings, read again every 15 s so the delivery figures move. */
export function useNotificationSettings() {
  const [settings, setSettings] = useState<NotificationSettings | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const agent = hasAgent();

  const load = useCallback(
    () =>
      fetchNotifications().then(setSettings, (e: unknown) => setError(e instanceof Error ? e.message : "ADBoard is not reachable")),
    [],
  );
  useEffect(() => {
    if (!agent) return;
    const first = setTimeout(() => void load(), 0);
    const timer = setInterval(() => {
      if (document.visibilityState === "visible") void load();
    }, 15_000);
    return () => {
      clearTimeout(first);
      clearInterval(timer);
    };
  }, [agent, load]);

  /** Why it was not saved, or null. */
  const save = async (update: NotificationUpdate): Promise<string | null> => {
    setBusy(true);
    try {
      setSettings(await saveNotifications(update));
      return null;
    } catch (e) {
      return e instanceof Error ? e.message : "Could not save";
    } finally {
      setBusy(false);
    }
  };

  return { agent, settings, error, busy, save, reload: () => void load() };
}

/**
 * Where events are sent, which ones, and when not. Addresses and tokens go to ADBoard and stay there: this card only
 * learns whether one is set.
 */
/** `bare`: no card frame or title (the desktop Settings pane supplies its own). */
export function NotificationsCard({ bare = false }: { bare?: boolean } = {}) {
  const { agent, settings, error, busy, save: put, reload } = useNotificationSettings();
  const [note, setNote] = useState<Note | null>(null);
  const [soundOn, setSoundOn] = useStoredFlag(alertSoundKey(), false);

  const save = async (update: NotificationUpdate) => {
    const problem = await put(update);
    setNote(problem ? { ok: false, text: problem } : null);
  };
  const quiet = settings?.quietHours;
  const setQuiet = (change: Partial<QuietHours>) => quiet && void save({ quietHours: { ...quiet, ...change } });
  const used = settings ? channelStates(settings).some((c) => c.state !== "unset") : false;

  return (
    <section
      className={bare ? "@container flex min-w-0 flex-col gap-3" : "@container flex min-w-0 flex-col gap-3 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)] p-4"}
      data-settings-notifications
    >
      <h3 className={bare ? "sr-only" : "t-heading text-[var(--pc-ink)]"}>Notifications</h3>
      {!agent && <p className="text-xs text-[var(--pc-muted)]">{NO_AGENT}.</p>}
      {agent && !settings && <p className="text-xs text-[var(--pc-muted)]">{error ?? "Loading…"}</p>}
      {settings && (
        <>
          <div className="flex flex-col gap-1">
            <h4 className="t-label text-[var(--pc-ink)]">Where to send</h4>
            <ChannelList settings={settings} busy={busy} save={put} reload={reload} />
          </div>
          <NoteLine note={note} data-notifications-note />
          <div className="flex flex-col gap-1" data-notifications-categories>
            <h4 className="t-label text-[var(--pc-ink)]">What to send</h4>
            {(Object.keys(CATEGORY_HINT) as EventCategory[]).map((category) => (
              <label key={category} className={rowClass}>
                <span className="flex min-w-0 flex-col">
                  <span className="text-sm text-[var(--pc-ink)]">{CATEGORY_LABEL[category]}</span>
                  <span className="text-meta text-[var(--pc-muted)]">{CATEGORY_HINT[category]}</span>
                </span>
                <select
                  value={settings.categories[category] ?? (category === "health" ? "warning" : "off")}
                  disabled={busy}
                  onChange={(e) => void save({ categories: { [category]: e.target.value as NotifyLevel } })}
                  className={dropdownClass}
                  data-notify-level={category}
                >
                  {LEVELS.map((level) => (
                    <option key={level.id} value={level.id}>
                      {level.label}
                    </option>
                  ))}
                </select>
              </label>
            ))}
          </div>
          <label className={rowClass} data-notify-offline>
            <span className="flex min-w-0 flex-col">
              <span className="text-sm text-[var(--pc-ink)]">Phone offline alerts</span>
              <span className="text-meta text-[var(--pc-muted)]">
                {settings.offlineAlertMins
                  ? `Only when a phone stays offline ${settings.offlineAlertMins} min, then again when it is back. Short drops stay in Events.`
                  : "Every time a phone drops, as the Phones level allows"}
              </span>
            </span>
            <select
              value={String(settings.offlineAlertMins)}
              disabled={busy}
              onChange={(e) => void save({ offlineAlertMins: Number(e.target.value) })}
              className={dropdownClass}
              data-notify-offline-mins
            >
              {[0, 2, 5, 10, 30, 60].map((m) => (
                <option key={m} value={m}>
                  {m === 0 ? "Every drop" : `Offline for ${m} min`}
                </option>
              ))}
              {![0, 2, 5, 10, 30, 60].includes(settings.offlineAlertMins) && <option value={settings.offlineAlertMins}>Offline for {settings.offlineAlertMins} min</option>}
            </select>
          </label>
          <label className={rowClass}>
            <span className="text-sm text-[var(--pc-ink)]">Message detail</span>
            <select value={settings.detail} disabled={busy} onChange={(e) => void save({ detail: e.target.value as "brief" | "full" })} className={dropdownClass} data-notify-detail>
              <option value="full">Full (reason, run, duration)</option>
              <option value="brief">Brief (title and phone)</option>
            </select>
          </label>
          <label className={rowClass}>
            <span className="flex min-w-0 flex-col">
              <span className="text-sm text-[var(--pc-ink)]">Cooldown</span>
              <span className="text-meta text-[var(--pc-muted)]">The same kind of event for the same phone is sent at most once per cooldown</span>
            </span>
            <select
              value={String(settings.cooldownSecs)}
              disabled={busy}
              onChange={(e) => void save({ cooldownSecs: Number(e.target.value) })}
              className={dropdownClass}
              data-notify-cooldown
            >
              {[0, 30, 120, 300, 900, 3600].map((s) => (
                <option key={s} value={s}>
                  {s === 0 ? "None" : s < 60 ? `${s} s` : `${s / 60} min`} per phone and event
                </option>
              ))}
              {![0, 30, 120, 300, 900, 3600].includes(settings.cooldownSecs) && <option value={settings.cooldownSecs}>{settings.cooldownSecs} s</option>}
            </select>
          </label>
          {quiet && (
            <div className="flex flex-col gap-1" data-quiet-hours>
              <h4 className="t-label text-[var(--pc-ink)]">Quiet hours</h4>
              <SwitchRow
                label="Hold notifications back at night"
                description={`Everything is still in Events. The times are this ADBoard computer's (now ${settings.clock ?? "unknown"}${settings.quietNow ? ", quiet hours are running" : ""}).`}
                checked={quiet.enabled}
                disabled={busy}
                onChange={(e) => setQuiet({ enabled: e.target.checked })}
                data-quiet-enabled
              />
              {quiet.enabled && (
                <>
                  <div className={rowClass}>
                    <span className="text-sm text-[var(--pc-ink)]">From and until</span>
                    <span className="flex items-center gap-2">
                      <TimeField label="Quiet hours start" value={quiet.start} disabled={busy} onCommit={(start) => setQuiet({ start })} />
                      <TimeField label="Quiet hours end" value={quiet.end} disabled={busy} onCommit={(end) => setQuiet({ end })} />
                    </span>
                  </div>
                  <label className={rowClass}>
                    <span className="text-sm text-[var(--pc-ink)]">Still send</span>
                    <select value={quiet.allow} disabled={busy} onChange={(e) => setQuiet({ allow: e.target.value as QuietHours["allow"] })} className={dropdownClass} data-quiet-allow>
                      {QUIET_ALLOW.map((level) => (
                        <option key={level.id} value={level.id}>
                          {level.label}
                        </option>
                      ))}
                    </select>
                  </label>
                </>
              )}
            </div>
          )}
          <div className="flex flex-col gap-1">
            <h4 className="t-label text-[var(--pc-ink)]">In this browser</h4>
            <SwitchRow
              label="Play a sound for new problems"
              description="While an ADBoard page is open, for warnings and errors. Remembered for this browser only."
              checked={soundOn}
              onChange={(e) => {
                setSoundOn(e.target.checked);
                // Heard at once, and the click lets the browser play later ones.
                if (e.target.checked) playAlertSound("warning");
              }}
              data-alert-sound
            />
          </div>
          {used && (settings.status.suppressed > 0 || (settings.status.quiet ?? 0) > 0) && (
            <p className="text-meta text-[var(--pc-muted)]" data-notify-status>
              Not sent since ADBoard started: {settings.status.suppressed} because of the cooldown, {settings.status.quiet ?? 0} in quiet hours.
            </p>
          )}
        </>
      )}
    </section>
  );
}

/** Saved when it is left or Enter is pressed: a time being typed is not a time yet. */
function TimeField({ label, value, disabled, onCommit }: { label: string; value: string; disabled: boolean; onCommit: (value: string) => void }) {
  const [draft, setDraft] = useState<string | null>(null);
  const commit = () => {
    if (draft && /^\d\d:\d\d$/.test(draft) && draft !== value) onCommit(draft);
    setDraft(null);
  };
  return (
    <input
      type="time"
      aria-label={label}
      value={draft ?? value}
      disabled={disabled}
      onChange={(e) => setDraft(e.target.value)}
      onBlur={commit}
      onKeyDown={(e) => e.key === "Enter" && commit()}
      className={cn(fieldClass, "w-28")}
    />
  );
}

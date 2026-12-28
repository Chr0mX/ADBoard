"use client";

import { useState } from "react";
import { dropdownClass, NoteLine, rowClass, type Note } from "@/components/adboard/desk/notification-channels";
import { useNotificationSettings } from "@/components/adboard/desk/notifications-card";
import { SettingReset } from "@/components/ui/setting-reset";
import { NO_AGENT } from "@/lib/events/client";
import { HEALTH_FIELDS } from "@/lib/events/settings-core";

/** Settings → Phone health: when a phone's battery, storage or live screen becomes an event. */
export function HealthBody() {
  const { agent, settings, error, busy, save } = useNotificationSettings();
  const [note, setNote] = useState<Note | null>(null);
  const limits = settings?.health;
  if (!limits) return <p className="text-xs text-[var(--pc-muted)]">{agent ? (settings ? "This ADBoard does not watch phone health yet. Update it first." : (error ?? "Loading…")) : `${NO_AGENT}.`}</p>;
  return (
    <div className="@container flex flex-col gap-1" data-health-limits>
      <p className="text-xs text-[var(--pc-muted)]">
        Past a limit ADBoard writes one event, and another when things are fine again. Notifications and automatic actions can use them.
      </p>
      {HEALTH_FIELDS.map((field) => {
        const value = limits[field.id];
        const choices = value === 0 || field.choices.includes(value) ? field.choices : [...field.choices, value].sort((a, b) => a - b);
        const usual = settings.healthDefaults?.[field.id];
        const set = (next: number) => void save({ health: { ...limits, [field.id]: next } }).then((problem) => setNote(problem ? { ok: false, text: problem } : null));
        return (
          <SettingReset
            key={field.id}
            // An older ADBoard does not say what its defaults are.
            changed={usual !== undefined && usual !== value}
            name={field.label}
            to={usual ? field.text(usual) : "Off"}
            disabled={busy}
            onReset={() => usual !== undefined && set(usual)}
          >
            <label className={rowClass}>
              <span className="flex min-w-0 flex-col">
                <span className="text-sm text-[var(--pc-ink)]">{field.label}</span>
                <span className="text-meta text-[var(--pc-muted)]">{field.hint}</span>
              </span>
              <select
                value={value}
                disabled={busy}
                onChange={(event) => set(Number(event.target.value))}
                className={dropdownClass}
                data-health-limit={field.id}
              >
                <option value={0}>Off</option>
                {choices.map((n) => (
                  <option key={n} value={n}>
                    {field.text(n)}
                  </option>
                ))}
              </select>
            </label>
          </SettingReset>
        );
      })}
      <NoteLine note={note} />
      <p className="text-meta text-[var(--pc-muted)]">Another ADBoard agent watches its own phones, with its own limits, and sends the events here.</p>
    </div>
  );
}

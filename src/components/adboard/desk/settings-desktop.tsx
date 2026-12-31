"use client";

import type { ReactNode } from "react";
import { useStoredString } from "@/hooks/use-stored-flag";
import { cn } from "@/lib/utils";
import { PanelFrame } from "@/components/adboard/desk/bits";
import { useAgentSessionInfo } from "@/components/adboard/sign-in-gate";
import { InstallOnIphone } from "@/components/adboard/desk/install-on-iphone";
import { NotificationsCard } from "@/components/adboard/desk/notifications-card";
import { HealthBody } from "@/components/adboard/desk/health-limits";
import { AutoRulesBody } from "@/components/adboard/desk/auto-rules";
import { TextReadingBody } from "@/components/adboard/desk/text-reading";
import { StreamSettings } from "@/components/adboard/desk/stream-settings";
import { VirtualDisplayCard } from "@/components/adboard/desk/virtual-display-card";
import { IosToolsCard } from "@/components/adboard/desk/ios-tools-card";
import { AccountBody, AppearanceBody, ControlBody, GridBody } from "@/components/adboard/desk/settings-panel";
import { TaskbarEditor, TaskbarReset } from "@/components/adboard/taskbar-editor";
import { AccessBody } from "@/components/adboard/desk/access-settings";
import { McpBody } from "@/components/adboard/desk/mcp-settings";
import { AuthLogBody, SecurityBody } from "@/components/adboard/desk/security-panel";
import { ControllersBody, NodeModeBody } from "@/components/adboard/desk/node-settings";
import { SETTINGS_CATEGORY_KEY, pickCategory, type SettingsCategory } from "@/lib/ui/settings-categories";

/*
 * Desktop Settings: a category list on the left, one category on the right.
 * Every control is the same component the phone layout shows (see
 * settings-panel.tsx), so nothing here has its own state; only the grouping
 * and the frame differ.
 */


interface Entry {
  id: string;
  label: string;
  group: string;
  title: string;
  blurb: string;
  action?: ReactNode;
  body: ReactNode;
}

export function SettingsDesktop() {
  const session = useAgentSessionInfo();
  const [stored, setStored] = useStoredString(SETTINGS_CATEGORY_KEY);
  const hasAccount = session.authRequired || session.canSetPassword;

  const entries: Entry[] = [
    { id: "stream", label: "Stream", group: "Phones", title: "Stream", blurb: "The live video, the phones' own display, and power. Each card says whom it changes.", body: <StreamSettings bare /> },
    { id: "virtual", label: "Virtual displays", group: "Phones", title: "Virtual displays", blurb: "Extra Android screens that run their own apps.", body: <VirtualDisplayCard bare /> },
    { id: "ios", label: "iPhone tools", group: "Phones", title: "iPhone tools", blurb: "What iPhones need on this computer, with a download for the parts ADBoard can fetch.", body: <IosToolsCard bare /> },
    { id: "text", label: "Text reading", group: "Phones", title: "Text reading", blurb: "The engine that reads text on phone screens for macros and AI clients.", body: <TextReadingBody /> },
    { id: "control", label: "Control", group: "Controls", title: "Control", blurb: "Keyboard, touch, cursor, stats and the phone Tools layout.", body: <ControlBody /> },
    { id: "grid", label: "Grid view", group: "Controls", title: "Grid view", blurb: "How the phone tiles are arranged.", body: <GridBody /> },
    { id: "taskbar", label: "Phone taskbar", group: "Controls", title: "Phone taskbar", blurb: "Which tools sit beside Back, Home and Recent.", action: <TaskbarReset />, body: <TaskbarEditor /> },
    { id: "appearance", label: "Appearance", group: "Look", title: "Appearance", blurb: "Dark or light, the colour theme, and the font used for technical values.", body: <AppearanceBody /> },
    { id: "notifications", label: "Notifications", group: "Alerts and account", title: "Notifications", blurb: "Send problems and finished macro runs to Discord, ntfy, Telegram, a webhook or a browser.", body: <NotificationsCard bare /> },
    { id: "health", label: "Phone health", group: "Alerts and account", title: "Phone health", blurb: "When a hot battery, full storage or a stalled live screen becomes an event.", body: <HealthBody /> },
    { id: "rules", label: "Automatic actions", group: "Alerts and account", title: "Automatic actions", blurb: "When something happens to a phone, let ADBoard do something about it.", body: <AutoRulesBody /> },
    ...(hasAccount
      ? [{ id: "account", label: "Account", group: "Alerts and account", title: "Account", blurb: "Password and sign-in.", body: <AccountBody /> } satisfies Entry]
      : []),
    ...(session.authRequired
      ? [
          { id: "security", label: "Security", group: "Alerts and account", title: "Security", blurb: "Passkeys, two-step sign-in, and the browsers that are signed in.", body: <SecurityBody /> } satisfies Entry,
          { id: "access", label: "Access and proxy", group: "Alerts and account", title: "Access and proxy", blurb: "Skip sign-in on this computer, and tell ADBoard about your reverse proxy.", body: <AccessBody /> } satisfies Entry,
          { id: "auth-log", label: "Sign-in log", group: "Alerts and account", title: "Sign-in log", blurb: "Who signed in, how, and from which address.", body: <AuthLogBody /> } satisfies Entry,
        ]
      : []),
    ...(hasAccount
      ? [{ id: "mcp", label: "MCP server", group: "Alerts and account", title: "MCP server", blurb: "Let AI clients see and control your phones.", body: <McpBody /> } satisfies Entry]
      : []),
    ...(session.isGlobalAdmin
      ? [
          { id: "node", label: "Node mode", group: "This computer", title: "Node mode", blurb: "Whether this ADBoard is a controller or an agent.", body: <NodeModeBody /> } satisfies Entry,
          { id: "controllers", label: "Controllers", group: "This computer", title: "Controllers", blurb: "Other ADBoard controllers, and the one to follow as an agent.", body: <ControllersBody /> } satisfies Entry,
        ]
      : []),
  ];
  const categories: SettingsCategory[] = entries.map(({ id, label, group }) => ({ id, label, group }));
  const current = entries.find((entry) => entry.id === pickCategory(categories, stored)) ?? entries[0];
  const groups = [...new Set(entries.map((entry) => entry.group))];

  return (
    <PanelFrame title="Settings" panel="settings" clean>
      <InstallOnIphone />
      <div className="grid min-h-0 gap-x-8 gap-y-3 lg:grid-cols-[13rem_minmax(0,1fr)]" data-settings-desktop>
        {/* Narrow windows: one select instead of the list. */}
        <select
          className="h-10 rounded-lg border border-[var(--pc-line)] bg-[var(--pc-paper)] px-2 text-sm text-[var(--pc-ink)] lg:hidden"
          aria-label="Settings category"
          value={current.id}
          onChange={(event) => setStored(event.target.value)}
          data-settings-select
        >
          {groups.map((group) => (
            <optgroup key={group} label={group}>
              {entries
                .filter((entry) => entry.group === group)
                .map((entry) => (
                  <option key={entry.id} value={entry.id}>
                    {entry.label}
                  </option>
                ))}
            </optgroup>
          ))}
        </select>

        <nav aria-label="Settings categories" className="hidden flex-col gap-4 lg:flex" data-settings-nav-list>
          {groups.map((group) => (
            <div key={group} className="flex flex-col gap-0.5">
              <h3 className="px-2 pb-1 text-xs font-medium text-[var(--pc-muted)]">{group}</h3>
              {entries
                .filter((entry) => entry.group === group)
                .map((entry) => {
                  const selected = entry.id === current.id;
                  return (
                    <button
                      key={entry.id}
                      type="button"
                      aria-current={selected ? "page" : undefined}
                      data-settings-category={entry.id}
                      onClick={() => setStored(entry.id)}
                      className={cn(
                        "flex h-9 items-center rounded-md px-2 text-left text-sm",
                        selected
                          ? "bg-[var(--pc-accent-soft)] font-medium text-[var(--pc-ink)]"
                          : "text-[var(--pc-ink)]/85 hover:bg-[var(--pc-accent-soft)]/60",
                      )}
                    >
                      {entry.label}
                    </button>
                  );
                })}
            </div>
          ))}
        </nav>

        <section className="flex min-w-0 max-w-2xl flex-col gap-3" aria-labelledby="settings-title" data-settings-pane={current.id}>
          <header className="flex items-start justify-between gap-3 border-b border-[var(--pc-line)] pb-3">
            <div>
              <h2 id="settings-title" className="font-display text-lg font-semibold text-[var(--pc-ink)]">
                {current.title}
              </h2>
              <p className="text-xs text-[var(--pc-muted)]">{current.blurb}</p>
            </div>
            {current.action}
          </header>
          {current.body}
        </section>
      </div>
    </PanelFrame>
  );
}

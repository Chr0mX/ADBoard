"use client";

import { useStoredFlag, useStoredString } from "@/hooks/use-stored-flag";
import { useToolsLayout } from "@/hooks/use-tools-layout";
import {
  MODE_CHOICES,
  parseModeChoice,
  THEME_DARK_KEY,
  THEME_LIGHT_KEY,
  THEME_MODE_KEY,
  type ThemeModeChoice,
} from "@/lib/ui/themes";
import { DARK_THEMES, DEFAULT_DARK_THEME, DEFAULT_LIGHT_THEME, LIGHT_THEMES, themeFor, type ThemeMeta, type ThemeMode } from "@/lib/ui/themes";
import { DEFAULT_MONO_FONT, MONO_FONTS, MONO_FONT_KEY, MONO_FONT_SAMPLE, parseMonoFont } from "@/lib/ui/mono-fonts";
import { formatGridLayout, parseGridLayout } from "@/lib/ui/grid-layout";
import { parseMobileStatsMode } from "@/lib/ui/mobile-stats-mode";
import { ChoiceGroup } from "@/components/ui/choice-group";
import { SettingReset } from "@/components/ui/setting-reset";
import { SwitchRow } from "@/components/ui/switch";
import { appKey } from "@/lib/ui/app-key";
import { DENSITY_KEY, parseDensity } from "@/lib/ui/density";
import { TOOLS_LAYOUT_KEY, TOOLS_PLACE_KEY } from "@/lib/ui/tools-layout";
import { TaskbarEditor, TaskbarReset } from "@/components/adboard/taskbar-editor";
import { useDesk } from "@/components/adboard/desk/desk-context";
import { androidPhones, isIphone } from "@/lib/devices/phone-kind";
import { PanelFrame } from "@/components/adboard/desk/bits";
import { ScrcpyOptions } from "@/components/adboard/scrcpy-options";
import { useAgentSessionInfo } from "@/components/adboard/sign-in-gate";
import { TOUCH_DIAGNOSTICS_KEY } from "@/components/adboard/touch-diagnostics";
import { TOUCH_KEY } from "@/lib/prefs-keys";
import { InstallOnIphone } from "@/components/adboard/desk/install-on-iphone";
import { NotificationsCard } from "@/components/adboard/desk/notifications-card";
import { HealthBody } from "@/components/adboard/desk/health-limits";
import { AutoRulesBody } from "@/components/adboard/desk/auto-rules";
import { TextReadingBody } from "@/components/adboard/desk/text-reading";
import { VirtualDisplayCard } from "@/components/adboard/desk/virtual-display-card";
import { IosToolsCard } from "@/components/adboard/desk/ios-tools-card";
import { AccessBody } from "@/components/adboard/desk/access-settings";
import { ControllersBody, NodeModeBody } from "@/components/adboard/desk/node-settings";
import { McpBody } from "@/components/adboard/desk/mcp-settings";
import { AuthLogBody, SecurityBody } from "@/components/adboard/desk/security-panel";

/**
 * One place for the app's existing settings. Nothing here has its own
 * state: every control reads and writes the same stored value as the
 * control it mirrors (stream options, stats mode, grid arrangement, cursor
 * mode, keyboard, taskbar pins, account), so changes show up everywhere.
 */
const CARD = "flex min-w-0 flex-col gap-2 rounded-xl border border-[var(--pc-line)] bg-[var(--pc-panel)] p-4";
const CARD_TITLE = "t-heading text-[var(--pc-ink)]";

/** Stream options for the target phones. */
export function StreamBody() {
  const desk = useDesk();
  const targets = androidPhones(desk.targets);
  const target = (isIphone(desk.activeDevice) ? null : desk.activeDevice) ?? targets[0] ?? null;
  return (
    <>
      <p className="text-xs text-[var(--pc-muted)]">
        {!target && isIphone(desk.activeDevice)
          ? `${desk.activeDevice?.name} is an iPhone: it has no quality, audio, screen-off or stay-awake setting.`
          : `Quality, audio and screen-off for ${targets.length > 1 ? `${targets.length} target phones` : (target?.name ?? "the selected phone")}.`}{" "}
        Size on all phones and Quiet Mode change every online Android phone.
      </p>
      <ScrcpyOptions targetIds={targets.map((d) => d.id)} serial={target?.serial ?? null} disabled={!target} settings />
    </>
  );
}

/** Keyboard, touch diagnostics, phone Tools layout, cursor mode, stats line. */
export function ControlBody() {
  const [statsRaw, setStatsRaw] = useStoredString("adboard-mobile-stats-mode");
  const statsShown = parseMobileStatsMode(statsRaw) === "show";
  const statsDefault = parseMobileStatsMode(null) === "show";
  const [cursorMode, setCursorMode] = useStoredFlag("adboard-cursor-mode", false);
  const [keyboardOn, setKeyboardOn] = useStoredFlag("adboard-keyboard", true);
  const [touchOn, setTouchOn] = useStoredFlag(TOUCH_KEY, true);
  const [toolsLayout, setToolsLayout] = useToolsLayout();
  const [touchDiagnostics, setTouchDiagnostics] = useStoredFlag(TOUCH_DIAGNOSTICS_KEY, false);
  const [, setLayoutRaw] = useStoredString(TOOLS_LAYOUT_KEY);
  const [placeRaw, setPlaceRaw] = useStoredString(appKey(TOOLS_PLACE_KEY));
  return (
    <>
      <SettingReset inset changed={!keyboardOn} name="Keyboard injection" to="on" onReset={() => setKeyboardOn(true)}>
        <SwitchRow
          label="Keyboard injection"
          description="Typing on this computer goes to the target phones"
          checked={keyboardOn}
          onChange={(event) => setKeyboardOn(event.target.checked)}
          data-settings-keyboard
        />
      </SettingReset>
      <SettingReset inset changed={!touchOn} name="Touch" to="on" onReset={() => setTouchOn(true)}>
        <SwitchRow
          label="Touch"
          description="Clicks and taps on the picture go to the target phones. Off, the picture is only for watching. For this browser"
          checked={touchOn}
          onChange={(event) => setTouchOn(event.target.checked)}
          data-settings-touch
        />
      </SettingReset>
      <SettingReset inset changed={touchDiagnostics} name="Touch diagnostics" to="off" onReset={() => setTouchDiagnostics(false)}>
        <SwitchRow
          label="Touch diagnostics"
          description="Marks each tap and shows which control received it (for checking taps on an iPhone)"
          checked={touchDiagnostics}
          onChange={(event) => setTouchDiagnostics(event.target.checked)}
          data-settings-touch-diagnostics
        />
      </SettingReset>
      <SettingReset changed={toolsLayout !== "console"} name="Tools layout" to="Bottom panel" onReset={() => setLayoutRaw(null)}>
        <div className="flex flex-col gap-1.5 py-1" data-settings-tools-layout>
          <div>
            <p className="text-sm text-[var(--pc-ink)]">Tools on a phone screen</p>
            <p className="text-xs text-[var(--pc-muted)]">
              A rail on the right edge, or a panel along the bottom. Drag the rail&apos;s grip, or the folded Tools key, to move it up or down
            </p>
          </div>
          <div className="flex gap-2">
            {(["rail", "console"] as const).map((layout) => (
              <button
                key={layout}
                type="button"
                className="pc-toggle pc-toggle-sm"
                aria-pressed={toolsLayout === layout}
                onClick={() => setToolsLayout(layout)}
              >
                {layout === "rail" ? "Side rail" : "Bottom panel"}
              </button>
            ))}
          </div>
        </div>
      </SettingReset>
      <SettingReset changed={placeRaw !== null} name="Tools position" to="near the top for the rail, the middle for the folded key" onReset={() => setPlaceRaw(null)} />
      <SettingReset inset changed={cursorMode} name="Cursor mode" to="off" onReset={() => setCursorMode(false)}>
        <SwitchRow
          label="Cursor mode"
          description="Send clicks and taps as a mouse, so the phone shows a pointer"
          checked={cursorMode}
          onChange={(event) => setCursorMode(event.target.checked)}
          data-settings-cursor
        />
      </SettingReset>
      <SettingReset inset changed={statsShown !== statsDefault} name="Stats on phones" to={statsDefault ? "on" : "off"} onReset={() => setStatsRaw(null)}>
        <SwitchRow
          label="Stats on phones"
          description="The stats line under the phone (size, battery, CPU, fps…) scrolls across on a phone screen"
          checked={statsShown}
          onChange={(event) => setStatsRaw(event.target.checked ? "show" : "hide")}
          data-settings-stats
        />
      </SettingReset>
    </>
  );
}

/** One theme as a swatch: its own page colour, text colour and the accent / status dots. */
function ThemeSwatch({ theme, selected, onSelect }: { theme: ThemeMeta; selected: boolean; onSelect: () => void }) {
  const p = theme.palette;
  return (
    <button
      type="button"
      role="radio"
      aria-checked={selected}
      onClick={onSelect}
      data-theme-swatch={theme.id}
      className="flex min-w-0 flex-col gap-1.5 rounded-lg border-2 px-2.5 py-2 text-left outline-none focus-visible:ring-2 focus-visible:ring-[var(--pc-accent)]"
      // The swatch shows the theme's own colours, not the current theme's.
      style={{ background: p.paper, color: p.ink, borderColor: selected ? p.accent : `color-mix(in srgb, ${p.ink} 18%, ${p.paper})` }}
    >
      <span className="flex items-center gap-1" aria-hidden>
        {[p.accent, p.signal, p.warn, p.danger].map((color, i) => (
          <span key={i} className="size-3 rounded-full" style={{ background: color }} />
        ))}
        <span className="ml-auto h-3 w-6 rounded-sm" style={{ background: p.panel, border: `1px solid color-mix(in srgb, ${p.ink} 20%, ${p.paper})` }} />
      </span>
      <span className="truncate text-sm font-medium">{theme.name}</span>
    </button>
  );
}

/** Mode (Dark / Light / System) and the colour theme for each mode. Applies at once. */
export function ThemeBody() {
  const [modeRaw, setModeRaw] = useStoredString(THEME_MODE_KEY);
  const [darkRaw, setDarkRaw] = useStoredString(THEME_DARK_KEY);
  const [lightRaw, setLightRaw] = useStoredString(THEME_LIGHT_KEY);
  const mode = parseModeChoice(modeRaw);
  const pick = (list: ThemeMode, id: string) => {
    if (list === "dark") setDarkRaw(id);
    else setLightRaw(id);
    // Choosing a theme of the other mode shows it, unless the mode follows the system.
    if (mode !== "system" && mode !== list) setModeRaw(list);
  };
  const group = (list: ThemeMode, themes: ReadonlyArray<ThemeMeta>, saved: string | null, label: string) => {
    const current = themeFor(list, saved).id;
    const first = list === "dark" ? DEFAULT_DARK_THEME : DEFAULT_LIGHT_THEME;
    return (
      <div className="flex flex-col gap-1.5" data-settings-theme-list={list}>
        <p className="text-sm text-[var(--pc-ink)]">{label}</p>
        <ChoiceGroup label={label} className="grid grid-cols-2 gap-2 sm:grid-cols-3">
          {themes.map((theme) => (
            <ThemeSwatch key={theme.id} theme={theme} selected={theme.id === current} onSelect={() => pick(list, theme.id)} />
          ))}
        </ChoiceGroup>
        <SettingReset
          changed={current !== first}
          name={label}
          to={themes.find((theme) => theme.id === first)?.name ?? first}
          onReset={() => (list === "dark" ? setDarkRaw(null) : setLightRaw(null))}
        />
      </div>
    );
  };
  return (
    <div className="flex flex-col gap-3 py-1" data-settings-theme>
      <div className="flex flex-col gap-1.5" data-settings-theme-mode>
        <div>
          <p className="text-sm text-[var(--pc-ink)]">Theme</p>
          <p className="text-xs text-[var(--pc-muted)]">Dark or light, or follow this device. The same on the desktop page and the phone app.</p>
        </div>
        <ChoiceGroup className="pc-segmented" label="Theme mode">
          {MODE_CHOICES.map((choice) => (
            <button
              key={choice.id}
              type="button"
              role="radio"
              aria-checked={mode === choice.id}
              className="pc-segment"
              data-theme-mode={choice.id}
              onClick={() => setModeRaw((choice.id satisfies ThemeModeChoice) === "dark" ? null : choice.id)}
            >
              {choice.label}
            </button>
          ))}
        </ChoiceGroup>
        <SettingReset changed={mode !== "dark"} name="Theme" to="Dark" onReset={() => setModeRaw(null)} />
      </div>
      {group("dark", DARK_THEMES, darkRaw, "Dark theme")}
      {group("light", LIGHT_THEMES, lightRaw, "Light theme")}
    </div>
  );
}

/** How close together the page at `/` sits. The phone app shows its text size instead. */
function DensityBody() {
  const [raw, setRaw] = useStoredString(DENSITY_KEY);
  const density = parseDensity(raw);
  return (
    <div className="flex flex-col gap-1.5 py-1" data-settings-density>
      <div>
        <p className="text-sm text-[var(--pc-ink)]">Density</p>
        <p className="text-xs text-[var(--pc-muted)]">
          Compact fits more on the page with a mouse or trackpad. On a touch screen buttons keep their full size, and the phone app has its own text size. For this browser
        </p>
      </div>
      <ChoiceGroup className="pc-segmented" label="Density">
        {(["comfortable", "compact"] as const).map((choice) => (
          <button
            key={choice}
            type="button"
            role="radio"
            aria-checked={density === choice}
            className="pc-segment"
            data-density-choice={choice}
            onClick={() => setRaw(choice === "compact" ? choice : null)}
          >
            {choice === "compact" ? "Compact" : "Comfortable"}
          </button>
        ))}
      </ChoiceGroup>
      <SettingReset changed={density !== "comfortable"} name="Density" to="Comfortable" onReset={() => setRaw(null)} />
    </div>
  );
}

/** Theme, density, and the font for technical values (serials, addresses, logs, sizes, fps). */
export function AppearanceBody() {
  const [raw, setRaw] = useStoredString(MONO_FONT_KEY);
  const id = parseMonoFont(raw);
  const current = MONO_FONTS.find((font) => font.id === id);
  return (
    <>
      <ThemeBody />
      <DensityBody />
      <div className="flex flex-col gap-1.5 py-1" data-settings-mono-font>
        <div>
          <p className="text-sm text-[var(--pc-ink)]">Font for technical values</p>
          <p className="text-xs text-[var(--pc-muted)]">
            Serials, addresses, logs, sizes and fps. Headings and the rest of the interface keep their fonts.
          </p>
        </div>
        <select
          value={id}
          onChange={(event) => setRaw(event.target.value === DEFAULT_MONO_FONT ? null : event.target.value)}
          aria-label="Font for technical values"
          data-settings-mono-font-select
          className="h-10 w-full max-w-xs rounded-lg border border-[var(--pc-line)] bg-[var(--pc-paper)] px-2 text-sm text-[var(--pc-ink)]"
        >
          {MONO_FONTS.map((font) => (
            <option key={font.id} value={font.id}>
              {font.label}
              {font.id === DEFAULT_MONO_FONT ? " (default)" : ""}
            </option>
          ))}
        </select>
        <p className="t-tech truncate rounded-lg border border-[var(--pc-line)] bg-[var(--pc-paper)] px-3 py-2 text-[var(--pc-ink)]" data-settings-mono-font-sample>
          {MONO_FONT_SAMPLE}
        </p>
        <SettingReset
          changed={id !== DEFAULT_MONO_FONT}
          name="Font for technical values"
          to={MONO_FONTS.find((font) => font.id === DEFAULT_MONO_FONT)?.label ?? DEFAULT_MONO_FONT}
          onReset={() => setRaw(null)}
        />
        {current?.kind === "system" && (
          <p className="text-xs text-[var(--pc-muted)]">
            This font comes from the device. If it is not installed here, the device&apos;s own monospace font is used.
          </p>
        )}
      </div>
    </>
  );
}

/** Grid arrangement and the grid bar. */
export function GridBody() {
  const [layoutRaw, setLayoutRaw] = useStoredString("adboard-grid-layout");
  const [barRaw, setBarRaw] = useStoredString("adboard-grid-bar");
  const layout = parseGridLayout(layoutRaw);
  return (
    <>
      <div className="flex flex-wrap items-center justify-between gap-2 text-sm text-[var(--pc-ink)]">
        <span>
          Arrangement: <strong data-settings-arrangement>{layout.mode === "auto" ? "Fit all" : `${layout.cols} × ${layout.rows}`}</strong>
        </span>
      </div>
      <SettingReset changed={layout.mode === "fixed"} name="Arrangement" to="Fit all" onReset={() => setLayoutRaw(formatGridLayout({ mode: "auto" }))} />
      <SettingReset inset changed={barRaw === "hidden"} name="Show the grid bar" to="on" onReset={() => setBarRaw(null)}>
        <SwitchRow
          label="Show the grid bar"
          description="Modes, Arrangement and Macro above the tiles"
          checked={barRaw !== "hidden"}
          onChange={(event) => setBarRaw(event.target.checked ? "shown" : "hidden")}
        />
      </SettingReset>
    </>
  );
}

/** Password and sign-out. */
export function AccountBody() {
  const session = useAgentSessionInfo();
  return (
    <>
      <p className="text-xs text-[var(--pc-muted)]">
        {session.authRequired
          ? session.viaBypass
            ? `Local admin on this computer (account ${session.username ?? "admin"}). No sign-in is needed here.`
            : `Signed in as ${session.username ?? "admin"}.`
          : "No password yet: needed before using ADBoard through a reverse proxy."}
      </p>
      <div className="flex flex-wrap gap-2">
        <button type="button" className="pc-toggle pc-toggle-md" onClick={session.openAccount}>
          {session.authRequired ? "Change password" : "Set password"}
        </button>
        {session.authRequired && !session.viaBypass && (
          <button type="button" className="pc-toggle pc-toggle-md" onClick={session.signOut}>
            Sign out
          </button>
        )}
      </div>
    </>
  );
}

/**
 * One place for the app's existing settings. Nothing here has its own
 * state: every control reads and writes the same stored value as the
 * control it mirrors (stream options, stats mode, grid arrangement, cursor
 * mode, keyboard, taskbar pins, account), so changes show up everywhere.
 * This stacked list is the phone layout; the desktop uses SettingsDesktop.
 */
export function SettingsPanel() {
  const session = useAgentSessionInfo();
  return (
    <PanelFrame title="Settings" panel="settings" clean description="Stream quality, keyboard, grid, notifications, account and taskbar.">
      <div className="lg:columns-2 lg:gap-3 [&>*]:mb-3 [&>*]:break-inside-avoid" data-settings-cards>
        <InstallOnIphone />
        <section className={CARD} data-settings-stream>
          <h3 className={CARD_TITLE}>Stream</h3>
          <StreamBody />
        </section>

        <section className={CARD} data-settings-control>
          <h3 className={CARD_TITLE}>Control</h3>
          <ControlBody />
        </section>

        <section className={CARD} data-settings-grid>
          <h3 className={CARD_TITLE}>Grid view</h3>
          <GridBody />
        </section>

        <section className={CARD} data-settings-taskbar>
          <div className="flex items-center justify-between gap-2">
            <h3 className={CARD_TITLE}>Phone taskbar</h3>
            <TaskbarReset />
          </div>
          <TaskbarEditor />
        </section>

        <section className={CARD} data-settings-appearance>
          <h3 className={CARD_TITLE}>Appearance</h3>
          <AppearanceBody />
        </section>

        {session.isGlobalAdmin && (
          <>
            <section className={CARD} data-settings-node>
              <h3 className={CARD_TITLE}>Node mode</h3>
              <NodeModeBody />
            </section>
            <section className={CARD} data-settings-controllers>
              <h3 className={CARD_TITLE}>Controllers</h3>
              <ControllersBody />
            </section>
          </>
        )}

        <VirtualDisplayCard />

        <IosToolsCard />

        <section className={CARD} data-settings-text>
          <h3 className={CARD_TITLE}>Text reading</h3>
          <TextReadingBody />
        </section>

        <NotificationsCard />

        <section className={CARD} data-settings-health>
          <h3 className={CARD_TITLE}>Phone health</h3>
          <HealthBody />
        </section>

        <section className={CARD} data-settings-rules>
          <h3 className={CARD_TITLE}>Automatic actions</h3>
          <AutoRulesBody />
        </section>

        {(session.authRequired || session.canSetPassword) && (
          <section className={CARD} data-settings-account>
            <h3 className={CARD_TITLE}>Account</h3>
            <AccountBody />
          </section>
        )}

        {session.authRequired && (
          <>
            <section className={CARD} data-settings-security>
              <h3 className={CARD_TITLE}>Security</h3>
              <SecurityBody />
            </section>
            <section className={CARD} data-settings-access>
              <h3 className={CARD_TITLE}>Access and proxy</h3>
              <AccessBody />
            </section>
            <section className={CARD} data-settings-auth-log>
              <h3 className={CARD_TITLE}>Sign-in log</h3>
              <AuthLogBody />
            </section>
          </>
        )}

        {(session.authRequired || session.canSetPassword) && (
          <section className={CARD} data-settings-mcp>
            <h3 className={CARD_TITLE}>MCP server</h3>
            <McpBody />
          </section>
        )}
      </div>
    </PanelFrame>
  );
}

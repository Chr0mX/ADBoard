/*
 * Which browser keys lib/prefs.ts saves in the ADBoard data folder, and for whom.
 * Pure lists, so a test can check them.
 */

/** Follow the person: the same in every browser, the newest change wins. */
export const USER_KEYS = [
  "adboard-keyboard",
  "adboard-cursor-mode",
  "adboard-scrcpy",
  "adboard-display-size",
  "adboard-clipboard-sync",
  "adboard-quiet-mode",
  "adboard-taskbar-pins",
  "adboard-taskbar-hidden",
  "adboard-grid-layout",
  "adboard-grid-bar",
  "adboard-mobile-stats-mode",
  "adboard-touch-diagnostics",
  "adboard-shell-history",
  // What the Add virtual display dialog starts from.
  "adboard-virtual-display-defaults",
  // How long a follower may wait for its screen, and how alike it has to be.
  "adboard-follow-wait",
  "adboard-follow-match",
  "adboard-mono-font",
  "adboard-theme-mode",
  "adboard-theme-dark",
  "adboard-theme-light",
] as const;

/** Layout of one browser. A browser seen for the first time copies the newest other browser's. */
export const BROWSER_KEYS = [
  "adboard-section",
  "adboard-active-device",
  "adboard-fill-window",
  "adboard-screens-collapsed",
  "adboard-devices-collapsed",
  // Phone Tools as a rail or a bottom panel: depends on this screen.
  "adboard-tools-layout",
  "adboard-tools-place",
  // How close together the page sits: depends on this screen too.
  "adboard-density",
  // What the phone list and the grid show, and in which order.
  "adboard-phone-view",
  "adboard-grid-view",
  "adboard-macro-dock",
  // The open page of Macros: Macros, Queue, Schedules or Phones.
  "adboard-macros-tab",
  "adboard-files-path",
  // Background video (Settings → Video / Performance): a property of this browser and machine.
  "adboard-video-bg-pause",
  "adboard-video-bg-fps",
  // The mobile app (/m) keeps its own layout so the two UIs never move each other.
  "adboard-m-section",
  "adboard-m-macro-dock",
  "adboard-m-macros-tab",
  "adboard-m-grid-view",
  "adboard-m-tools-place",
  "adboard-m-phone-view",
] as const;

/** Editor state of one browser. */
export const BUILDER_KEYS = ["adboard-automate-view", "adboard-shell-builder", "adboard-macro-view"] as const;

/*
 * Kept in this browser only, never saved for another one: they decide where touches from here go, and that must not
 * change because somebody did something in another browser.
 */

/**
 * A synced (or copied) "All" made a second browser send every touch to the whole fleet without anyone choosing it there.
 * The name differs from the key that used to be synced (`adboard-control-mode`), so a mode that came from another browser
 * is not picked up again.
 */
export const CONTROL_MODE_KEY = "adboard-control-mode-local";

/** Off is a guard against touching a phone by accident. Turning Touch on elsewhere must not lift it here. */
export const TOUCH_KEY = "adboard-touch";

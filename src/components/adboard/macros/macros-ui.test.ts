import "../../../lib/testing/tsx-loader.mjs";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

/* Draws the Macros pages to HTML. What needs clicks, keys or a real layout is in scripts/macros-ui-check.mjs. */

const DAILY = "Grand Summoners Dailies";
const tab = (id: string, name: string, targetIds: string[]) => ({ id, name, targetIds, steps: [], reference: { width: 1080, height: 1920 }, orientation: "any", scale: "stretch", stop: { mode: "cycles", cycles: 1, durationMs: 1000 }, jitterPx: 0 });
const tabs = [tab("daily", DAILY, ["p1"]), tab("lonely", "Nobody ticked", [])];
const phones = [{ id: "p1", name: "S24", status: "online" }];
const schedules = [
  { id: "a", target: { kind: "tab", tabId: "daily" }, kind: "cron", cron: "0 8 * * 1-5", at: 1, everyMinutes: 60, enabled: true, lastRunAt: 5, lastResult: "Skipped: no online phone ticked" },
  { id: "b", target: { kind: "tab", tabId: "daily" }, kind: "cron", cron: "0 8 * * 1-5", at: 1, everyMinutes: 60, enabled: false },
  { id: "c", target: { kind: "tab", tabId: "gone" }, kind: "every", at: Date.now() + 1e7, everyMinutes: 60, enabled: true },
  { id: "d", target: { kind: "tab", tabId: "lonely" }, kind: "event", event: { on: "webhook", cooldownSecs: 300 }, at: 8.64e15, everyMinutes: 60, enabled: true },
];
// The stores read the browser's storage; there is no agent and no document here.
const storage = new Map<string, string>([
  ["adboard-macro-schedules", JSON.stringify(schedules)],
  ["adboard-macro-queue", JSON.stringify([{ id: "q1", tabId: "daily" }, { id: "q2", tabId: "daily" }])],
]);
const localStorage = { getItem: (k: string) => storage.get(k) ?? null, setItem: (k: string, v: string) => void storage.set(k, v), removeItem: (k: string) => void storage.delete(k) };
Object.assign(globalThis, { localStorage, window: { localStorage, location: { origin: "http://adboard.test", pathname: "/" }, addEventListener() {}, removeEventListener() {}, setTimeout, setInterval: () => 0, clearInterval() {}, clearTimeout } });

const { createElement: h } = await import("react");
const { renderToStaticMarkup: draw } = await import("react-dom/server");
const { MacroViewBar, MacroScheduleShortcut } = await import("./macro-views");
const { SchedulesView } = await import("./schedules-view");
const { ScheduleForm } = await import("./schedule-form");
const { QueueView } = await import("./queue-view");
const { WebhookPanel } = await import("./webhook-panel");
const { SideDrawer } = await import("./side-drawer");

const nothing = () => {};
const text = (html: string) => html.replace(/<[^>]+>/g, " ").replace(/&#x27;/g, "'").replace(/&quot;/g, '"').replace(/\s+/g, " ");
const names = (html: string) => [...html.matchAll(/<button[^>]*?aria-label="([^"]+)"/g)].map((m) => m[1]);
/* eslint-disable @typescript-eslint/no-explicit-any -- the sample macros and phones hold only what these pages read */
const board = () => draw(h(SchedulesView, { tabs: tabs as any, devices: phones as any, Sheet: SideDrawer, onOpenMacro: nothing, onQueue: nothing }));
const form = (request: any, saved?: any) => draw(h(ScheduleForm, { request, saved, tabs: tabs as any, devices: phones as any, queueLength: 2, onSave: nothing, onCancel: nothing }));

test("Macros, Queue, Schedules and Phones are there without a macro being picked, for a Global Admin only", () => {
  const bar = draw(h(MacroViewBar, { view: "macros", onView: nothing, isGlobalAdmin: true }));
  assert.deepEqual([...bar.matchAll(/data-macro-view="(\w+)"/g)].map((m) => m[1]), ["macros", "queue", "schedules", "phones"]);
  assert.match(bar, /role="tablist"/);
  assert.equal(draw(h(MacroViewBar, { view: "macros", onView: nothing, isGlobalAdmin: false })), "");
});

test("a macro's own tabs are Steps, Run and Settings, on the desktop and in the phone app", () => {
  for (const file of ["./macros-desktop.tsx", "../../adboard-m/macros-mobile.tsx"]) {
    const source = readFileSync(new URL(file, import.meta.url), "utf8");
    const sections = source.slice(source.indexOf("const SECTIONS"), source.indexOf("] as const"));
    assert.deepEqual([...sections.matchAll(/\["(\w+)", "([^"]+)"\]/g)].map((m) => m[2]), ["Steps", "Run", "Settings"], file);
    assert.match(source, /!runOnly && [\s\S]{0,80}<MacroScheduleShortcut/, file);
  }
});

test("a macro counts its schedules and offers a new one", () => {
  const shortcut = text(draw(h(MacroScheduleShortcut, { tab: tabs[0] as any })));
  assert.match(shortcut, /Schedules \(2\)/);
  assert.match(shortcut, /Schedule this macro/);
  assert.doesNotMatch(draw(h(MacroScheduleShortcut, { tab: tab("new", "New", []) as any })), /data-macro-schedules-open/);
});

test("the form opened for a macro has that macro chosen, with its ticked phones", () => {
  const html = form({ mode: "new", target: "tab:daily" });
  assert.match(html, new RegExp(`<option value="tab:daily" selected="">${DAILY} \\(1 phone ticked\\)`));
  assert.match(form({ mode: "new", target: "queue" }), /aria-checked="true"[^>]*data-schedule-kind="queue"/);
  assert.match(text(form({ mode: "new", target: "tab:lonely" })), /No phones are ticked in this macro/);
});

test("the form shows a cron mistake, the ready-made times, and says what saving a change does", () => {
  const wrong = form({ mode: "edit", id: "a" }, { ...schedules[0], cron: "0 25 * * *" });
  assert.match(text(wrong), /Hour: 25 is out of range/);
  assert.match(wrong, /aria-invalid="true"[^>]*data-schedule-cron/);
  assert.match(text(wrong), /starts it over/);
  const right = form({ mode: "edit", id: "a" }, schedules[0]);
  assert.match(right, /aria-pressed="true"[^>]*data-schedule-chip="0 8 \* \* 1-5"/);
  for (const chip of ["Every 15 min", "Hourly", "Daily 08:00", "Weekdays 08:00", "Weekly"]) assert.ok(text(right).includes(chip), chip);
});

test("the list says when in words, warns, and gives every button a name of its own", () => {
  const html = board();
  const said = text(html);
  for (const part of ["Weekdays at 08:00", "Every 60 min", "Webhook trigger", "Triggered by POST", "This macro was deleted", "No phones are ticked in this macro", "Skipped"]) assert.ok(said.includes(part), part);
  assert.match(html, /data-count="active">3</);
  assert.match(html, /data-count="paused">1</);
  const all = names(html);
  assert.equal(new Set(all).size, all.length, all.join("\n"));
  assert.ok(all.includes(`Delete: ${DAILY}, Weekdays at 08:00`) && all.includes(`Delete: ${DAILY}, Weekdays at 08:00 (2)`));
  // The filters are one group for the arrow keys.
  assert.match(html, /role="radiogroup" aria-label="Show schedules"/);
  assert.equal([...html.matchAll(/data-schedule-filter="/g)].length, 5);
});

test("the queue's buttons name the macro and its place", () => {
  const html = draw(h(QueueView, { tabs: tabs as any, devices: phones as any, onOpenMacro: nothing, onSchedules: nothing }));
  const all = names(html);
  assert.ok(all.includes(`Remove from queue: ${DAILY}, place 2`));
  assert.equal(new Set(all).size, all.length);
  assert.match(text(html), /1 phone ticked, 1 online/);
  assert.match(text(html), /Run this queue automatically/);
});

test("a webhook key shows once, header first, and is gone from the panel afterwards", () => {
  const panel = (fresh: { address: string; key: string } | null) =>
    text(draw(h(WebhookPanel, { scheduleId: "d", name: "Farm", hasKey: true, fresh, busy: false, error: null, onNewKey: nothing, onClose: nothing })).replace(/value="([^"]*)"/g, ">$1<"));
  const shown = panel({ address: "http://adboard.test/hooks/macro/d", key: "s3cret" });
  assert.match(shown, /Authorization: Bearer s3cret/);
  assert.ok(shown.indexOf("Authorization: Bearer") < shown.indexOf("?key="));
  assert.match(shown, /logs of every reverse proxy/);
  const later = panel(null);
  assert.ok(!later.includes("s3cret") && later.includes("New key"));
  // Nothing about the key is written to the browser's storage anywhere in these pages.
  for (const file of ["./webhook-panel.tsx", "./schedules-view.tsx", "../../../lib/macro/hooks.ts"]) assert.doesNotMatch(readFileSync(new URL(file, import.meta.url), "utf8"), /localStorage|sessionStorage|useStoredString|writeUiState/, file);
});

#!/usr/bin/env node
/*
 * Clicks through Macros (its four pages, the schedule form, webhook keys, the queue) in headless Chromium, on the
 * desktop page and in the phone app at 390 px, in a light and a dark theme.
 *
 *   ADBOARD_FORCE_MOCK=1 ADBOARD_DATA_DIR=<temp folder> cargo run -p adboard-agent
 *   NEXT_PUBLIC_AGENT_URL=http://127.0.0.1:3848 npm run dev -- --webpack
 *   node scripts/macros-ui-check.mjs [--url http://127.0.0.1:3847] [--agent http://127.0.0.1:3848] [--shots <folder>]
 *     [--app desktop|phone] [--theme dark|light]
 *
 * It REPLACES the macros, schedules and queue of that agent, so it refuses one that already has macros: give it an
 * empty data folder. Exits 1 when something is not as it should be. A real phone's touch and Back key are not tested.
 */
import { mkdirSync } from "node:fs";
import { createRequire } from "node:module";

const args = {};
process.argv.slice(2).forEach((arg, i, all) => {
  if (arg.startsWith("--")) args[arg.slice(2)] = all[i + 1];
});
const URL_ = args.url ?? "http://127.0.0.1:3847";
const AGENT = args.agent ?? "http://127.0.0.1:3848";
if (args.shots) mkdirSync(args.shots, { recursive: true });
const { chromium } = createRequire(import.meta.url)("playwright");

let failed = 0;
let triedOldKey = false;
const ok = (good, what, seen = "") => {
  if (!good) failed += 1;
  console.log(`${good ? "ok  " : "FAIL"} ${what}${good || seen === "" ? "" : ` (${typeof seen === "string" ? seen : JSON.stringify(seen)})`}`);
};

const { token } = await (await fetch(`${AGENT}/api/bootstrap`)).json();
const api = async (path, init = {}) => {
  const res = await fetch(`${AGENT}${path}`, { ...init, headers: { "x-adboard-token": token, "content-type": "application/json" } });
  return { status: res.status, body: await res.json().catch(() => null) };
};
const put = async (name, value) => {
  const { body } = await api(`/api/store/${name}`);
  const res = await api(`/api/store/${name}`, { method: "PUT", body: JSON.stringify({ value, baseRev: body?.rev ?? 0 }) });
  if (res.status !== 200) throw new Error(`cannot save ${name}: ${res.status} ${JSON.stringify(res.body)}`);
};
const schedules = async () => (await api("/api/store/macro-schedules")).body.value ?? [];

const MARK = "macros-ui-check";
const step = { id: "st1", enabled: true, fingers: [{ id: "f1", x: 540, y: 960, startMs: 0, durationMs: 50 }], delayMs: 300 };
const macro = (id, name, targetIds) => ({ id, name, group: MARK, reference: { width: 1080, height: 1920 }, orientation: "any", steps: [step], stop: { mode: "cycles", cycles: 1, durationMs: 60_000 }, randomDelayMs: 0, randomOffsetPx: 0, targetIds });
const DAILY = "Grand Summoners Dailies";
const tabs = [macro("daily", DAILY, ["s24", "s23"]), macro("lonely", "Nobody ticked", []), macro("away", "Only offline phones", ["a52"])];
const EVENT_AT = 8.64e15;
const seed = [
  { id: "cron1", target: { kind: "tab", tabId: "daily" }, kind: "cron", cron: "5 20 * * *", at: Date.now(), everyMinutes: 60, enabled: true, lastRunAt: Date.now() - 3_600_000, lastResult: `Skipped: no online phone ticked in “${DAILY}”` },
  { id: "every1", target: { kind: "queue" }, kind: "every", at: Date.now() + 50 * 60_000, everyMinutes: 60, enabled: true },
  { id: "gone1", target: { kind: "tab", tabId: "deleted" }, kind: "cron", cron: "0 8 * * 1-5", at: Date.now(), everyMinutes: 60, enabled: false },
  { id: "lonely1", target: { kind: "tab", tabId: "lonely" }, kind: "cron", cron: "0 9 1 1 *", at: Date.now(), everyMinutes: 60, enabled: true },
  { id: "crash1", target: { kind: "tab", tabId: "daily" }, kind: "event", at: EVENT_AT, everyMinutes: 60, enabled: true, event: { on: "crash", package: "com.example.game", delaySecs: 10, cooldownSecs: 300 } },
  { id: "hook1", target: { kind: "tab", tabId: "daily" }, kind: "event", at: EVENT_AT, everyMinutes: 60, enabled: true, event: { on: "webhook", cooldownSecs: 300 } },
];
{
  const { body } = await api("/api/store/macros");
  const there = body?.value?.tabs ?? [];
  if (there.some((t) => t.group !== MARK && (t.steps?.length || t.flow))) throw new Error("This agent already has macros. Use an empty ADBOARD_DATA_DIR.");
}

const browser = await chromium.launch();
const errors = [];
async function open(path, { width, standard = false, zone = "Asia/Singapore" }) {
  const phone = width < 700;
  const context = await browser.newContext({ viewport: { width, height: phone ? 844 : 900 }, isMobile: phone, hasTouch: phone, deviceScaleFactor: args.shots ? 2 : 1, timezoneId: zone, permissions: ["clipboard-read", "clipboard-write"] });
  if (standard) {
    const caps = { manageUsers: false, viewAuditLog: false, manageSettings: false, manageGroups: false, administersPhones: false };
    await context.route("**/api/session", (route) => route.fulfill({ json: { authRequired: true, authenticated: true, username: "sam", role: "standard", isGlobalAdmin: false, capabilities: caps } }));
  }
  const page = await context.newPage();
  page.on("pageerror", (error) => errors.push(`${path}: ${error.message}`));
  page.on("console", (m) => m.type() === "error" && /hydrat|key prop|act\(|Maximum update/i.test(m.text()) && errors.push(m.text().slice(0, 200)));
  await page.goto(`${URL_}${path}`, { waitUntil: "domcontentloaded", timeout: 60_000 });
  return { page, context };
}
/** As Settings does it, once the saved settings have arrived (they would replace an earlier choice). */
async function setTheme(page, theme) {
  await page.waitForTimeout(500);
  await page.evaluate((mode) => {
    localStorage.setItem("adboard-theme-mode", mode);
    dispatchEvent(new StorageEvent("storage", { key: "adboard-theme-mode" }));
  }, theme);
}
const isDark = (page) => page.evaluate(() => document.documentElement.classList.contains("dark"));
const sideways = (page) => page.evaluate(() => {
  const wide = [...document.querySelectorAll("[data-desk-panel] *, [role=dialog] *")].filter((e) => e.scrollWidth > e.clientWidth + 1 && /auto|scroll/.test(getComputedStyle(e).overflowX));
  return { page: document.documentElement.scrollWidth - innerWidth, swipe: wide.map((e) => `${e.tagName}.${String(e.className).slice(0, 60)}`) };
});
const inSight = (page, selector) => page.locator(selector).evaluateAll((all) => all.every((e) => { const r = e.getBoundingClientRect(); return r.left >= 0 && r.right <= innerWidth && r.width > 0; }));
const small = (page, scope) => page.locator(`${scope} button, ${scope} select, ${scope} input:not([type=checkbox])`).evaluateAll((all) => all.filter((e) => { const r = e.getBoundingClientRect(); return r.width > 0 && r.height < 43.5 && !e.closest("[aria-hidden=true]"); }).map((e) => `${e.getAttribute("aria-label") ?? e.textContent?.trim()} ${Math.round(e.getBoundingClientRect().height)}px`));
const twice = (page, scope) => page.locator(`${scope} button, ${scope} input`).evaluateAll((all) => { const seen = new Map(); for (const e of all) { const n = e.getAttribute("aria-label") ?? e.textContent.trim(); seen.set(n, (seen.get(n) ?? 0) + 1); } return [...seen].filter(([, n]) => n > 1).map(([n]) => n); });

for (const app of ["desktop", "phone"].filter((a) => !args.app || a === args.app)) {
  for (const theme of ["dark", "light"].filter((t) => !args.theme || t === args.theme)) {
    const phone = app === "phone";
    const say = (text) => `[${app} ${theme}] ${text}`;
    const shot = async (page, name) => args.shots && (await page.waitForTimeout(250), await page.screenshot({ path: `${args.shots}/${app}-${theme}-${name}.png` }));
    await put("macros", { version: 1, activeId: "daily", tabs });
    await put("macro-schedules", seed);
    await put("macro-queue", [{ id: "q1", tabId: "daily" }, { id: "q2", tabId: "lonely" }, { id: "q3", tabId: "daily" }]);
    const { page, context } = await open(phone ? "/m/macros/" : "/", { width: phone ? 390 : 1440 });
    if (!phone) await page.evaluate(() => localStorage.setItem("adboard-section", "macros")).then(() => page.reload());
    const $ = (selector) => page.locator(selector);
    await $("[data-macro-views]").waitFor({ timeout: 60_000 });
    await setTheme(page, theme);

    /* the four pages */
    const names = await $("[data-macro-views] [role=tab]").allInnerTexts();
    ok(names.map((n) => n.trim()).join() === "Macros,Queue,Schedules,Phones", say("the four pages are there before a macro is picked"), names);
    ok(await inSight(page, "[data-macro-views] [role=tab]"), say("all four are in sight"));
    await shot(page, "1-macros");
    // A new browser starts where the last one was left, like every layout setting.
    await $("[data-macro-view=macros]").click();
    const other = phone ? "adboard-macros-tab" : "adboard-m-macros-tab";
    await page.evaluate((key) => localStorage.setItem(key, "queue"), other);
    if (phone) await $(`[data-macro-tab="${DAILY}"]`).click();
    await $("[data-macro-sections]").first().waitFor().catch(() => {});
    const inner = await $("[data-macro-section]").allInnerTexts();
    ok(inner.join() === "Steps,Run,Settings", say("a macro has only its own tabs"), inner);
    ok(await inSight(page, "[data-macro-section]"), say("they fit without swiping"));
    let flow = await sideways(page);
    ok(flow.page <= 0 && !flow.swipe.length, say("the macro page has nothing to swipe sideways"), flow);

    /* from a macro to its schedules */
    await $("[data-macro-section=run]").click();
    ok((await $("[data-macro-schedules-open]").innerText()).includes("(3)"), say("Run counts the macro's schedules"));
    await shot(page, "2-run");
    await $("[data-macro-schedules-open]").click();
    await $("[data-schedule-only]").waitFor();
    ok((await $("[data-schedule-item]").count()) === 3, say("Schedules (N) shows only those"));
    await $("[data-schedule-only] button").click();

    /* the board */
    ok((await $("[data-schedule-item]").count()) === 6, say("all schedules are listed"));
    ok((await $("[data-count=active]").innerText()) === "5" && (await $("[data-count=paused]").innerText()) === "1", say("the counts are right"));
    await page.waitForFunction(() => document.querySelector("[data-schedule-clock-note]"), null, { timeout: 8000 }).catch(() => {});
    ok(/UTC\+8/.test(await $("[data-schedule-clock-note]").first().innerText().catch(() => "")), say("another time zone is said"));
    const texts = await $("[data-schedule-when-text]").allInnerTexts();
    for (const text of ["Every day at 20:05", "Every 60 min", "Weekdays at 08:00", "When com.example.game crashes · wait 10 s", "Webhook trigger"]) ok(texts.includes(text), say(`plain words: ${text}`), texts);
    const warnings = await $("[data-schedule-warning]").allInnerTexts();
    for (const part of ["deleted", "No phones are ticked", "no key yet"]) ok(warnings.some((w) => w.includes(part)), say(`warning: ${part}`), warnings);
    // 20:05 on the agent's clock, shown in this browser's.
    ok(/\b\d\d?:05/.test(await $('[data-schedule-item]:has-text("20:05") [data-schedule-next]').innerText()), say("the next run is counted down with its time"));
    ok((await $("[data-schedule-last=skipped]").innerText()).includes("no online phone ticked"), say("a skipped run says why"));
    ok((await twice(page, "[data-schedule-list]")).length === 0, say("no two buttons have the same name"), await twice(page, "[data-schedule-list]"));
    flow = await sideways(page);
    ok(flow.page <= 0 && !flow.swipe.length, say("the board has nothing to swipe sideways"), flow);
    if (phone) ok((await small(page, "[data-m-macros]")).length === 0, say("everything is at least 44 px high"), await small(page, "[data-m-macros]"));
    await shot(page, "3-schedules");

    /* filters by keyboard */
    await $("[data-schedule-filter=all]").focus();
    for (let i = 0; i < 3; i += 1) await page.keyboard.press("ArrowRight");
    ok((await $("[data-schedule-filter=events]").getAttribute("aria-checked")) === "true" && (await $("[data-schedule-item]").count()) === 1, say("arrow keys move the filter"));
    await page.keyboard.press("Home");
    await $("[data-schedule-search]").fill("crashes");
    ok((await $("[data-schedule-item]").count()) === 1, say("search narrows the list"));
    await $("[data-schedule-search]").fill("");

    /* new schedule for one macro */
    await $("[data-macro-view=macros]").click();
    if (phone) await $(`[data-macro-tab="${DAILY}"]`).click();
    await $("[data-macro-section=run]").click();
    await $("[data-macro-schedule-this]").click();
    const dialog = page.getByRole("dialog", { name: "New schedule" });
    await dialog.waitFor();
    ok((await $("[data-schedule-target]").inputValue()) === "tab:daily", say("+ Schedule this macro chooses the macro"));
    await page.waitForFunction(() => document.querySelectorAll("[data-schedule-preview] li").length === 3, null, { timeout: 8000 });
    ok(true, say("three next runs are shown"));
    ok((await $("[role=dialog] [data-schedule-clock-note]").count()) === 1, say("the form says the clocks differ"));
    await $("[data-schedule-cron]").fill("0 25 * * *");
    await page.waitForFunction(() => /out of range/.test(document.querySelector("[data-schedule-problem]")?.textContent ?? ""), null, { timeout: 8000 });
    ok((await $("[data-schedule-preview] li").count()) === 0, say("a mistake is said and shows no times"));
    await shot(page, "4-form-mistake");
    await $("[data-schedule-save]").click();
    ok((await dialog.count()) === 1 && (await schedules()).length === 6, say("a mistake cannot be saved"));
    ok(await page.evaluate(() => document.activeElement?.hasAttribute("data-schedule-cron")), say("focus goes to the mistake"));
    await $('[data-schedule-chip="0 8 * * 1-5"]').click();
    ok((await $("[data-schedule-cron]").inputValue()) === "0 8 * * 1-5", say("a ready-made time fills in the expression"));
    await page.waitForTimeout(600);
    flow = await sideways(page);
    ok(flow.page <= 0 && !flow.swipe.length, say("the form has nothing to swipe sideways"), flow);
    if (phone) ok((await small(page, "[role=dialog]")).length === 0, say("the form is at least 44 px high throughout"), await small(page, "[role=dialog]"));
    await shot(page, "5-form");
    // Focus stays in the dialog.
    for (let i = 0; i < 40; i += 1) await page.keyboard.press("Tab");
    ok(await page.evaluate(() => Boolean(document.activeElement?.closest("[role=dialog]"))), say("Tab stays in the form"));
    await page.keyboard.press("Escape");
    await dialog.waitFor({ state: "detached" });
    ok(await page.waitForFunction(() => document.activeElement?.hasAttribute("data-schedule-new"), null, { timeout: 2000 }).then(() => true, () => false), say("Escape closes it, and focus has a place"), await page.evaluate(() => document.activeElement?.outerHTML.slice(0, 200)));

    /* closing with Back on the phone */
    await $("[data-schedule-new]").click();
    await dialog.waitFor();
    ok((await $("[data-schedule-target]").inputValue()) === "", say("New schedule chooses nothing by itself"));
    if (phone) {
      await page.waitForTimeout(200);
      await page.goBack();
      await dialog.waitFor({ state: "detached", timeout: 5000 });
      ok(page.url().includes("/m/macros") && (await $("[data-macro-schedules]").count()) === 1, say("Back closes the sheet and stays on Schedules"));
      await $("[data-schedule-new]").click();
      await dialog.waitFor();
    }

    /* a webhook: the key once */
    await $("[data-schedule-when=webhook]").click();
    await $("[data-schedule-target]").selectOption("tab:away");
    await $("[data-schedule-save]").click();
    await $("[data-webhook-reveal]").waitFor({ timeout: 8000 });
    const key = await $("[data-webhook-key] input").inputValue();
    const curl = await $("[data-webhook-curl] textarea").inputValue();
    ok(/^[0-9a-f]{48}$/.test(key), say("the key is shown after saving"));
    ok(curl.includes(`Authorization: Bearer ${key}`) && !curl.includes("?key="), say("the example sends it in a header"));
    ok(/logs of every reverse proxy/.test(await $("[data-webhook-query-note]").innerText()), say("?key= comes with its warning"));
    await shot(page, "6-webhook-key");
    await page.waitForTimeout(900);
    const hook = (await schedules()).find((s) => s.target.tabId === "away");
    ok(hook?.at === EVENT_AT && hook.kind === "event", say("it is saved with the far-future date"));
    const called = await fetch(`${AGENT}/hooks/macro/${hook.id}`, { method: "POST", headers: { authorization: `Bearer ${key}` } });
    ok([200, 409].includes(called.status), say("the key is accepted by the agent"), String(called.status));
    await $("[data-webhook-done]").click();
    ok(!(await page.content()).includes(key) && !(await page.evaluate(() => JSON.stringify({ ...localStorage, ...sessionStorage }))).includes(key), say("closing it leaves the key nowhere in the browser"));

    /* a new key asks first, and ends the old one */
    await page.getByRole("button", { name: /^URL and key: Only offline phones/ }).click();
    await $("[data-webhook-new]").click();
    const ask = page.getByRole("dialog", { name: "Make a new key?" });
    await ask.waitFor();
    await page.keyboard.press("Escape");
    ok((await ask.count()) === 0 && (await $("[data-webhook-panel]").count()) === 1, say("Escape answers only the question on top"));
    await $("[data-webhook-new]").click();
    await ask.getByRole("button", { name: "Make new key" }).click();
    await $("[data-webhook-reveal]").waitFor();
    // Once a run: the agent slows a caller down after a few wrong keys.
    if (!triedOldKey) {
      triedOldKey = true;
      const old = await fetch(`${AGENT}/hooks/macro/${hook.id}`, { method: "POST", headers: { authorization: `Bearer ${key}` } });
      ok(old.status === 404, say("the old key stopped working"), String(old.status));
    }
    await page.keyboard.press("Escape");
    ok((await $("[data-webhook-panel]").count()) === 0, say("Escape closes the key"));

    /* duplicate, edit, switch, delete */
    await page.getByRole("button", { name: `Duplicate: ${DAILY}, Every day at 20:05` }).click();
    await page.waitForTimeout(900);
    let saved = await schedules();
    const copy = saved.filter((s) => s.cron === "5 20 * * *").find((s) => s.id !== "cron1");
    ok(copy?.enabled === false && copy.lastRunAt === undefined, say("a copy is paused and has not run"), copy);
    ok((await twice(page, "[data-schedule-list]")).length === 0, say("the copy's buttons have names of their own"));
    await page.getByRole("button", { name: `Edit: ${DAILY}, Every day at 20:05 (2)` }).click();
    ok((await $("[data-schedule-cron]").inputValue()) === "5 20 * * *" && /starts it over/.test(await $("[data-schedule-form]").innerText()), say("editing shows the schedule and what saving does"));
    await $("[data-schedule-cron]").fill("30 21 * * *");
    await page.waitForTimeout(500);
    await $("[data-schedule-save]").click();
    await page.getByRole("switch", { name: `Turn on: ${DAILY}, Every day at 21:30` }).check();
    await page.waitForTimeout(900);
    saved = await schedules();
    ok(saved.find((s) => s.id === copy.id)?.cron === "30 21 * * *" && saved.find((s) => s.id === copy.id).enabled, say("the change and the switch are saved"));
    await page.getByRole("button", { name: /^Delete: Only offline phones/ }).click();
    const sure = page.getByRole("dialog", { name: "Delete this schedule?" });
    ok(/Only offline phones.*Webhook trigger.*stops working/s.test(await sure.innerText()), say("deleting names the schedule and its webhook"));
    await shot(page, "7-delete");
    await sure.getByRole("button", { name: "Delete schedule" }).click();
    await page.waitForTimeout(900);
    ok(!(await schedules()).some((s) => s.id === hook.id) && !(await api("/api/macro/hooks")).body.ids.includes(hook.id), say("the schedule and its key are gone"));

    /* the queue */
    await $("[data-schedule-manage-queue]").click();
    await $("[data-macro-queue]").waitFor();
    ok((await twice(page, "[data-macro-queue-list]")).length === 0, say("the queue's buttons say which entry"), await twice(page, "[data-macro-queue-list]"));
    flow = await sideways(page);
    ok(flow.page <= 0 && !flow.swipe.length, say("the queue has nothing to swipe sideways"), flow);
    if (phone) ok((await small(page, "[data-m-macros]")).length === 0, say("the queue is at least 44 px high throughout"), await small(page, "[data-m-macros]"));
    await shot(page, "8-queue");
    await $("[data-macro-queue-run]").click();
    await $("[data-macro-queue-stop], [data-macro-queue-item][data-state=done]").first().waitFor({ timeout: 8000 }).catch(async () => ok(false, say("the queue starts"), await $("[data-macro-queue]").innerText()));
    ok(true, say("the queue runs"));
    await $("[data-macro-queue-run]").waitFor({ timeout: 30_000 });
    ok((await $("[data-macro-queue-item]").nth(1).getAttribute("data-state")) !== "", say("each entry says how it went"));
    await $("[data-macro-queue-schedule]").click();
    ok((await $("[data-schedule-kind=queue]").getAttribute("aria-checked")) === "true", say("Run this queue automatically chooses the queue"));
    await $("[data-schedule-when=crash]").click();
    ok(/not the queue/.test(await $("[data-schedule-form]").innerText()), say("a phone event cannot start the queue, and says so"));
    await page.keyboard.press("Escape");

    /* phones, and where it was left */
    await $("[data-macro-view=phones]").click();
    ok((await $("[data-macro-phones]").count()) === 1, say("Phones shows every phone's macro"));
    flow = await sideways(page);
    ok(flow.page <= 0 && !flow.swipe.length, say("Phones has nothing to swipe sideways"), flow);
    await shot(page, "9-phones");
    const kept = await page.evaluate((key) => [localStorage.getItem(key), localStorage.getItem(key === "adboard-macros-tab" ? "adboard-m-macros-tab" : "adboard-macros-tab")], other);
    ok((await isDark(page)) === (theme === "dark"), say("it stayed in that theme"));
    ok(kept[0] === "queue" && kept[1] === "phones", say("each app remembers its own page"), kept);

    await context.close();
  }
}

/* nothing yet: a browser that has seen no schedules, so it has none to bring back */
for (const app of ["desktop", "phone"].filter((a) => !args.app || a === args.app)) {
  for (const theme of ["dark", "light"].filter((t) => !args.theme || t === args.theme)) {
    const phone = app === "phone";
    const say = (text) => `[${app} ${theme}] ${text}`;
    await put("macro-schedules", []);
    const { page, context } = await open(phone ? "/m/macros/" : "/", { width: phone ? 390 : 1440 });
    if (!phone) await page.evaluate(() => localStorage.setItem("adboard-section", "macros")).then(() => page.reload());
    const $ = (selector) => page.locator(selector);
    await $("[data-macro-view=schedules]").click();
    await $("[data-schedule-starters]").waitFor({ timeout: 20_000 });
    await setTheme(page, theme);
    if (args.shots) await page.screenshot({ path: `${args.shots}/${app}-${theme}-10-empty.png` });
    await $("[data-schedule-starter=crash]").click();
    ok((await $("[data-schedule-when=crash]").getAttribute("aria-checked")) === "true", say("a starter opens the form filled in"));
    await context.close();
  }
}

/* the Macro panel beside the phone: only a line that leads to Schedules */
await put("macro-schedules", seed);
for (const [path, width] of [["/", 1440], ["/m/control/", 390]]) {
  const { page, context } = await open(path, { width });
  await page.evaluate(() => (localStorage.setItem("adboard-section", "control"), localStorage.setItem("adboard-macro-dock", "open"), localStorage.setItem("adboard-m-macro-dock", "open"))).then(() => page.reload());
  const pill = page.locator("[data-macro-dock-next-run]");
  await pill.waitFor({ timeout: 30_000 });
  await page.waitForTimeout(800);
  ok(/^Next scheduled run in \d+ h/.test(await pill.innerText()), `[macro panel ${path}] says when it runs next`, await pill.innerText());
  ok((await page.locator("[data-macro-dock] [data-schedule-form]").count()) === 0, `[macro panel ${path}] has no schedule form of its own`);
  await pill.click();
  await page.locator("[data-schedule-only]").waitFor({ timeout: 10_000 });
  ok((await page.locator("[data-schedule-item]").count()) === 3, `[macro panel ${path}] leads to this macro's schedules`);
  await context.close();
}

/* a Standard User */
for (const [path, width] of [["/", 1440], ["/m/macros/", 390]]) {
  const { page, context } = await open(path, { width, standard: true });
  if (path === "/") await page.evaluate(() => (localStorage.setItem("adboard-section", "macros"), localStorage.setItem("adboard-macros-tab", "schedules"))).then(() => page.reload());
  else await page.evaluate(() => localStorage.setItem("adboard-m-macros-tab", "schedules")).then(() => page.reload());
  await page.locator("[data-macro-run-only]").waitFor({ timeout: 30_000 });
  ok((await page.locator("[data-macro-views], [data-macro-schedules], [data-macro-queue], [data-macro-schedule-this]").count()) === 0, `[standard user ${path}] no Queue, Schedules or schedule buttons`);
  await context.close();
}
ok(errors.length === 0, "no page errors", errors);
await browser.close();
console.log(failed ? `${failed} failed` : "all good");
process.exit(failed ? 1 : 0);

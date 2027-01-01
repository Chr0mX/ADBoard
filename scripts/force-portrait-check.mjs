#!/usr/bin/env node
/*
 * Clicks Force portrait in headless Chromium: the phone's Tools (rail and bottom panel), More tools and Manage, on the
 * desktop page and in the phone app at 390 px, in a light and a dark theme.
 *
 *   ADBOARD_FORCE_MOCK=1 ADBOARD_MOCK_IOS=1 ADBOARD_DATA_DIR=<temp folder> cargo run -p adboard-agent
 *   NEXT_PUBLIC_AGENT_URL=http://127.0.0.1:3848 npm run dev -- --webpack
 *   node scripts/force-portrait-check.mjs [--url http://127.0.0.1:3847] [--agent http://127.0.0.1:3848] [--shots <folder>]
 *     [--app desktop|phone] [--theme dark|light]
 *
 * The mock phones keep their own state, so this is the whole way through the agent. Refusals are made up here. Nothing
 * about a real phone is tested. Exits 1 when something is not as it should be.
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
const ok = (good, what, seen = "") => {
  if (!good) failed += 1;
  console.log(`${good ? "ok  " : "FAIL"} ${what}${good || seen === "" ? "" : ` (${typeof seen === "string" ? seen : JSON.stringify(seen)})`}`);
};
const { token } = await (await fetch(`${AGENT}/api/bootstrap`)).json();
const headers = { "x-adboard-token": token, "content-type": "application/json" };
const ask = async (ids, arg) => (await (await fetch(`${AGENT}/api/device/command`, { method: "POST", headers, body: JSON.stringify({ targetIds: ids, op: "forcePortrait", arg }) })).json()).results;
const mode = async (id) => /mode: (\w+)/.exec((await ask([id], "status"))[0].output)?.[1];
await fetch(`${AGENT}/api/devices/s24/virtual-display`, { method: "POST", headers, body: JSON.stringify({ width: 1080, height: 1920, dpi: 420 }) });

const browser = await chromium.launch();
const errors = [];
for (const app of ["desktop", "phone"].filter((a) => !args.app || a === args.app)) {
  for (const theme of ["dark", "light"].filter((t) => !args.theme || t === args.theme)) {
    const phone = app === "phone";
    const say = (text) => `[${app} ${theme}] ${text}`;
    await ask(["s24", "s23", "pixel"], "off");
    const context = await browser.newContext({ viewport: { width: phone ? 390 : 1440, height: phone ? 844 : 900 }, isMobile: phone, hasTouch: phone, deviceScaleFactor: args.shots ? 2 : 1 });
    const page = await context.newPage();
    page.setDefaultTimeout(15_000);
    page.on("pageerror", (error) => errors.push(error.message));
    let refuse = "";
    await page.route("**/api/device/command", async (route) => {
      const body = route.request().postDataJSON();
      if (!refuse || body?.op !== "forcePortrait" || body.arg === "status") return route.continue();
      if (refuse === "strict") {
        const response = await route.fetch({ postData: JSON.stringify({ ...body, arg2: "lock" }) });
        const json = await response.json();
        for (const r of json.results) r.output = `${r.output.replace("strict: supported", "strict: unsupported")}\nnote: Strict is not supported on this phone (Unknown command: fixed-to-user-rotation). The standard lock is on.`;
        return route.fulfill({ response, json });
      }
      const results = body.targetIds.map((id) => ({ deviceId: id, deviceName: id.toUpperCase(), ok: false, error: "the phone refused user_rotation: Permission denial" }));
      return route.fulfill({ json: { id: "x", op: body.op, results }, headers: { "access-control-allow-origin": URL_, "access-control-allow-credentials": "true" } });
    });
    const open = async (section, layout = "rail") => {
      await page.goto(`${URL_}${phone ? (section === "control" ? "/m/control/" : "/m/more/manage/") : "/"}`, { waitUntil: "domcontentloaded", timeout: 60_000 });
      // The page takes its settings from the agent first; choose after that.
      await page.waitForTimeout(1500);
      await page.evaluate(([t, l]) => {
        for (const [key, newValue] of [["adboard-theme-mode", t], ["adboard-tools-layout", l]]) {
          localStorage.setItem(key, newValue);
          dispatchEvent(new StorageEvent("storage", { key, newValue }));
        }
      }, [theme, layout]);
      if (!phone) {
        const name = section === "control" ? "Control" : "Manage";
        await page.getByRole("link", { name, exact: true }).or(page.getByRole("button", { name, exact: true })).or(page.getByRole("tab", { name, exact: true })).first().click();
      }
      await page.waitForTimeout(400);
      ok((await page.evaluate(() => document.documentElement.classList.contains("dark"))) === (theme === "dark"), say(`${section}: the theme is on`));
    };
    const shot = (name) => args.shots && page.screenshot({ path: `${args.shots}/${app}-${theme}-${name}.png` });
    const fits = async (where, what) => {
      const wide = await page.evaluate((w) => ({ page: document.documentElement.scrollWidth - innerWidth, off: [...document.querySelectorAll(`${w} *`)].filter((e) => { const b = e.getBoundingClientRect(); return b.width > 0 && !e.matches(".sr-only") && (b.right > innerWidth + 1 || b.left < -1); }).length }), where);
      ok(wide.page <= 0 && !wide.off, say(`${what}: nothing past the edge`), wide);
      if (phone) {
        const small = await page.evaluate(() => [...document.querySelectorAll("[data-force-portrait], [data-force-portrait-strict], [data-portrait-batch] button")].map((e) => (e.closest("label") ?? e).getBoundingClientRect().height).filter((h) => h > 0 && h < 44));
        ok(!small.length, say(`${what}: 44 px to press`), small);
      }
    };
    const main = page.locator("[data-force-portrait]:visible").first();
    const strict = page.locator("[data-force-portrait-strict]:visible").first();
    const note = page.locator("[data-force-portrait-note]:visible").first();
    const isOn = async (l) => (await l.getAttribute("aria-pressed")) === "true" || (await l.evaluate((e) => e.checked === true));
    const press = async (l) => { await l.click(); await page.waitForTimeout(450); };

    // The floating Tools are the phone app's; the desktop page has More tools.
    for (const layout of phone ? ["rail", "console"] : []) {
      await open("control", layout);
      const block = `[data-tools-layout='${layout}']`;
      const key = page.locator("[data-tools-side-key]");
      if (await key.count()) await key.click();
      await page.locator(block).waitFor();
      if (layout === "rail") await page.locator("[data-tools-group=stream]").click();
      await main.waitFor();
      ok(!(await isOn(main)) && (await strict.count()) === 0, say(`${layout}: off to begin with`));
      await press(main);
      ok((await isOn(main)) && !(await isOn(strict)) && (await mode("s24")) === "lock", say(`${layout}: on is the standard lock`));
      await press(strict);
      ok((await isOn(strict)) && (await mode("s24")) === "strict", say(`${layout}: Strict`));
      await shot(layout);
      await fits(layout === "rail" ? "[data-tools-list]" : block, layout);
      if (layout === "rail") await page.locator("[data-tools-group=view]").click();
      ok(await page.locator("[data-rotate-hint]:visible").first().isVisible(), say(`${layout}: says what Rotate does now`));
      if (layout === "rail") await page.locator("[data-tools-group=stream]").click();
      refuse = "all";
      await press(main);
      ok((await isOn(main)) && (await note.innerText()).includes("Permission denial"), say(`${layout}: a refusal keeps the switch and says why`));
      refuse = "";
      await press(main);
      ok(!(await isOn(main)) && (await mode("s24")) === "off", say(`${layout}: off`));
      await press(main);
      refuse = "strict";
      await press(strict);
      ok((await isOn(main)) && !(await isOn(strict)) && (await note.innerText()).includes("Strict is not supported"), say(`${layout}: Strict that the phone has not got goes back, the lock stays`));
      await shot(`${layout}-unsupported`);
      refuse = "";
      await press(main);
    }

    if (!phone) await open("control");
    const more = page.locator("[data-more-tools]:visible").first();
    if (!phone) {
      await more.click();
      await press(main);
      ok((await isOn(main)) && (await mode("s24")) === "lock" && (await page.locator("[data-rotate-hint]:visible").count()) === 1, say("More tools: on, and it says what Rotate does now"));
      await main.scrollIntoViewIfNeeded();
      await shot("more");
      await fits("#pc-more-tools", "More tools");
      await press(main);
    }

    await open("manage");
    await page.getByRole("button", { name: "Actions", exact: true }).click();
    const boxes = page.locator("[data-batch-select] [role=checkbox]:visible, [data-batch-select] input[type=checkbox]:visible");
    for (let i = 0; i < (await boxes.count()); i += 1) {
      const box = boxes.nth(i);
      if (!(await box.isDisabled()) && (await box.getAttribute("aria-checked")) !== "true" && !(await box.evaluate((e) => e.checked === true))) await box.click();
    }
    const batch = page.locator("[data-portrait-batch]");
    await batch.getByRole("radio", { name: "Strict" }).click();
    await batch.getByRole("button", { name: "Turn on Force portrait" }).click();
    const dialog = page.locator("[data-confirm-open]");
    await dialog.waitFor();
    const said = (await dialog.innerText()).replace(/\s+/g, " ");
    ok(/S24, S23, Pixel/.test(said) && /1 iPhone, 1 virtual display/.test(said) && (await mode("s23")) === "off", say("Manage asks first, with the phones and what it skips"), said);
    await shot("manage-ask");
    await page.keyboard.press("Escape");
    ok((await mode("s23")) === "off", say("Escape changes nothing"));
    await batch.getByRole("button", { name: "Turn on Force portrait" }).click();
    await dialog.getByRole("button", { name: "Turn on" }).click();
    await dialog.waitFor({ state: "detached" });
    ok((await mode("s23")) === "strict" && (await mode("pixel")) === "strict", say("a yes changes them all"));
    await batch.scrollIntoViewIfNeeded();
    await shot("manage");
    await fits("[data-portrait-batch]", "Manage");
    await batch.getByRole("button", { name: "Turn off Force portrait" }).click();
    await dialog.getByRole("button", { name: "Turn off" }).click();
    await dialog.waitFor({ state: "detached" });
    ok((await mode("s23")) === "off", say("and off again"));
    await context.close();
  }
}
ok(!errors.length, "no errors in the page", errors);
await browser.close();
console.log(failed ? `${failed} failed` : "all good");
process.exit(failed ? 1 : 0);

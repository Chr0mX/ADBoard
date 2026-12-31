#!/usr/bin/env node
/*
 * Clicks through Settings → Stream in headless Chromium, on the desktop page and in the phone app at 390 px, in a light and
 * a dark theme: what each card sends, what waits for Apply or for a yes, and that a refusal puts the page back.
 *
 *   ADBOARD_FORCE_MOCK=1 ADBOARD_MOCK_IOS=1 ADBOARD_DATA_DIR=<temp folder> cargo run -p adboard-agent
 *   NEXT_PUBLIC_AGENT_URL=http://127.0.0.1:3848 npm run dev -- --webpack
 *   node scripts/stream-settings-check.mjs [--url http://127.0.0.1:3847] [--agent http://127.0.0.1:3848] [--shots <folder>]
 *     [--app desktop|phone] [--theme dark|light]
 *
 * It changes the stream settings of that agent. The answers to the two requests under test are made up here, so nothing
 * about a real encoder, `wm size` or HEVC is tested. Exits 1 when something is not as it should be.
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
const devices = await (await fetch(`${AGENT}/api/devices`, { headers })).json();
const fleet = Array.isArray(devices) ? devices : devices.devices;
if (!fleet.some((d) => d.serial.includes("#vd"))) await fetch(`${AGENT}/api/devices/s24/virtual-display`, { method: "POST", headers, body: JSON.stringify({ width: 1080, height: 1920, dpi: 420 }) });

const browser = await chromium.launch();
const errors = [];
for (const app of ["desktop", "phone"].filter((a) => !args.app || a === args.app)) {
  for (const theme of ["dark", "light"].filter((t) => !args.theme || t === args.theme)) {
    const phone = app === "phone";
    const say = (text) => `[${app} ${theme}] ${text}`;
    const context = await browser.newContext({ viewport: { width: phone ? 390 : 1440, height: phone ? 844 : 900 }, isMobile: phone, hasTouch: phone, deviceScaleFactor: args.shots ? 2 : 1 });
    const page = await context.newPage();
    page.on("pageerror", (error) => errors.push(error.message));
    page.on("console", (m) => m.type() === "error" && /hydrat|key prop|Maximum update/i.test(m.text()) && errors.push(m.text().slice(0, 200)));
    const sent = [];
    let refuse = false;
    const names = new Map();
    const answer = (route, kind) => {
      const body = route.request().postDataJSON();
      if (kind === "size" && body.op !== "displaySize") return route.continue();
      sent.push({ kind, ...body });
      const results = body.targetIds.map((id) => ({ deviceId: id, deviceName: names.get(id) ?? id, ok: !refuse, error: refuse ? "the phone said no" : null }));
      return route.fulfill({ json: { ...body, restarted: refuse ? [] : body.targetIds, results }, headers: { "access-control-allow-origin": URL_, "access-control-allow-credentials": "true" } });
    };
    await page.route("**/api/scrcpy/options", (route) => (route.request().method() === "POST" ? answer(route, "stream") : route.continue()));
    await page.route("**/api/device/command", (route) => (route.request().method() === "POST" ? answer(route, "size") : route.continue()));
    await page.goto(`${URL_}${phone ? "/m/more/settings/" : "/"}`, { waitUntil: "domcontentloaded", timeout: 60_000 });
    if (!phone) await page.evaluate(() => { localStorage.setItem("adboard-section", "settings"); localStorage.setItem("adboard-settings-category", "stream"); }).then(() => page.reload());
    const $ = (selector) => page.locator(selector);
    const text = async (selector) => (await $(selector).allInnerTexts()).join(" ").replace(/\s+/g, " ");
    const took = async (kind) => { await page.waitForTimeout(150); const mine = sent.filter((s) => s.kind === kind); return mine; };
    await $("[data-stream-settings]").waitFor({ timeout: 60_000 });
    await page.waitForFunction(() => Number(document.querySelector("[data-display-phones]")?.dataset.displayPhones) > 0, null, { timeout: 30_000 });
    await page.waitForTimeout(700);
    await page.evaluate((mode) => { localStorage.setItem("adboard-theme-mode", mode); dispatchEvent(new StorageEvent("storage", { key: "adboard-theme-mode" })); }, theme);
    await page.waitForTimeout(300);
    ok((await page.evaluate(() => document.documentElement.classList.contains("dark"))) === (theme === "dark"), say("the theme is on"));
    const size = { width: phone ? 390 : 1440, height: phone ? 844 : 900 };
    const shot = async (name) => {
      if (!args.shots) return;
      await page.setViewportSize({ ...size, height: 4000 });
      await $("[data-stream-settings]").screenshot({ path: `${args.shots}/${app}-${theme}-${name}.png` });
      await page.setViewportSize(size);
    };

    /* start from Balanced */
    if ((await $("[data-scrcpy-quality]").getAttribute("data-scrcpy-quality")) !== "balanced") await $("[data-stream-preset=balanced]").click();
    await page.waitForTimeout(300);
    await shot("1-start");

    /* layout */
    ok((await $("[data-stream-card]").evaluateAll((all) => all.map((e) => e.dataset.streamCard))).join() === "video,display,power,clipboard", say("four cards"));
    const wide = await page.evaluate(() => ({ page: document.documentElement.scrollWidth - innerWidth, inside: [...document.querySelectorAll("[data-stream-settings], [data-stream-settings] *")].filter((e) => e.scrollWidth > e.clientWidth + 1 && getComputedStyle(e).display !== "inline" && !e.matches("input, select, .sr-only")).map((e) => `${e.tagName} ${e.textContent.slice(0, 40)}`) }));
    ok(wide.page <= 0 && !wide.inside.length, say("nothing is wider than the page"), wide);
    const measure = () => page.evaluate(() => [...document.querySelectorAll("[data-stream-settings] :is(button, select, input:not([type=checkbox]), label.pc-choice-row)")].map((e) => [e.getAttribute("aria-label") ?? e.textContent.trim().slice(0, 40), Math.round(e.getBoundingClientRect().height)]).filter(([, h]) => h > 0 && h < 44));
    if (phone) ok(!(await measure()).length, say("everything pressed is 44 px high"), await measure());

    /* the presets */
    sent.length = 0;
    await $("[data-stream-preset=balanced]").focus();
    await page.keyboard.press("ArrowDown");
    ok(await $("[data-stream-preset=high]").evaluate((e) => e === document.activeElement), say("the arrow keys move between presets"));
    ok(!(await took("stream")).length, say("and restart nothing"));
    await page.keyboard.press("Enter");
    let posts = await took("stream");
    ok(posts.length === 1 && posts[0].quality === "high" && !(await took("size")).length, say("Enter sends that preset, once, and no display size"), sent);
    ok((await $("[data-stream-preset=high]").getAttribute("aria-checked")) === "true", say("it is chosen"));
    ok(!posts[0].targetIds.some((id) => id.includes("#vd") || /iphone/i.test(id)), say("not to iPhones or virtual displays"), posts[0].targetIds);
    refuse = true;
    await $("[data-stream-preset=low]").click();
    await page.waitForTimeout(250);
    ok((await $("[data-stream-preset=high]").getAttribute("aria-checked")) === "true" && (await text("[data-scrcpy-note]")).includes("the phone said no"), say("a refused preset goes back and says why"), await text("[data-scrcpy-note]"));
    for (const [what, selector] of [["audio", "[data-scrcpy-audio]"], ["screen off", "[data-scrcpy-screen]"]]) {
      await $(selector).click();
      await page.waitForTimeout(250);
      ok(!(await $(selector).isChecked()), say(`a refused ${what} goes back`));
    }
    await $("[data-stream-codec=h265]").click();
    await page.waitForTimeout(250);
    ok((await $("[data-stream-codec=h264]").getAttribute("aria-checked")) === "true", say("a refused codec goes back"));
    refuse = false;

    /* Custom */
    sent.length = 0;
    await $("[data-stream-preset=custom]").click();
    await $("[data-scrcpy-custom-size]").fill("50");
    await $("[data-scrcpy-custom-fps]").fill("500");
    ok((await $("[data-scrcpy-custom-size]").getAttribute("aria-invalid")) === "true" && (await $("[data-scrcpy-custom-fps]").getAttribute("aria-invalid")) === "true", say("values out of range are marked"));
    ok(await $("[data-scrcpy-custom-apply]").isDisabled(), say("and cannot be applied"));
    await shot("2-custom-wrong");
    await $("[data-scrcpy-custom-size]").fill("600");
    await $("[data-scrcpy-custom-fps]").fill("24");
    ok((await text("[data-stream-compare]")).includes("downscaled for smoother viewing"), say("smaller than the phone: says it is downscaled"), await text("[data-stream-compare]"));
    await $("[data-scrcpy-custom-size]").fill("4096");
    ok((await text("[data-stream-compare]")).includes("won't add extra detail"), say("larger than the phone: says it adds nothing"));
    await $("[data-scrcpy-custom-size]").fill("0");
    ok((await text("[data-stream-compare]")).includes("matches the phone's current display size"), say("0: says it matches the phone"));
    ok(!sent.length && (await text("[data-scrcpy-unsaved]")).includes("Unsaved changes"), say("typing sends nothing and says it is not saved"), sent);
    ok((await text("[data-stream-now]")).includes("In use: High"), say("what is in use is still named"));
    await shot("3-custom-pending");
    refuse = true;
    await $("[data-scrcpy-custom-apply]").click();
    await page.waitForTimeout(300);
    ok((await $("[data-scrcpy-custom-fps]").inputValue()) === "24" && (await text("[data-stream-now]")).includes("In use: High"), say("a refused Apply keeps what was typed, and what is in use"));
    refuse = false;
    sent.length = 0;
    await $("[data-scrcpy-custom-apply]").click();
    posts = await took("stream");
    ok(posts.length === 1 && posts[0].quality === "custom" && posts[0].maxSize === 0 && posts[0].maxFps === 24 && !(await took("size")).length, say("Apply sends the values once, and no display size"), sent);
    ok((await text("[data-scrcpy-unsaved]")).trim() === "" && (await $("[data-scrcpy-custom-apply]").isDisabled()), say("then nothing is left to apply"));
    const same = await page.evaluate(() => { const seen = new Map(); for (const e of document.querySelectorAll("[data-stream-settings] button")) { const n = e.getAttribute("aria-label") ?? e.textContent.trim(); seen.set(n, (seen.get(n) ?? 0) + 1); } return [...seen].filter(([, n]) => n > 1); });
    ok(!same.length, say("no two buttons have the same name"), same);

    /* this browser's own switch */
    sent.length = 0;
    await $("[data-stream-hevc]").click();
    ok((await page.evaluate(() => localStorage.getItem("adboard-video-hevc"))) === "off" && !sent.length, say("Decode HEVC directly stays in this browser"));
    await $("[data-stream-hevc]").click();
    ok((await page.evaluate(() => localStorage.getItem("adboard-video-hevc"))) === null, say("and leaves no trace when on"));

    /* the phones' own display */
    const card = await text("[data-stream-card=display]");
    ok(/iPhone[^:.]*, an iPhone's size cannot be changed/.test(card) && /keeps the size it was made with/.test(card), say("the display card names the iPhone and the virtual display it skips"), card);
    sent.length = 0;
    const choice = $('[data-display-choice="900x1600@320"]');
    await choice.click();
    const dialog = $("[data-confirm-open]");
    await dialog.waitFor();
    const said = (await dialog.innerText()).replace(/\s+/g, " ");
    const changing = (await text("[data-display-phones]")).match(/will change: (.*?)\. /)?.[1].replace(/ \([^)]*\)/g, "") ?? "?";
    ok(said.includes(changing) && !sent.length, say("it asks first and names the phones"), { said, changing });
    if (args.shots) await page.screenshot({ path: `${args.shots}/${app}-${theme}-4-ask.png` });
    await page.keyboard.press("Escape");
    ok(!sent.length && (await choice.evaluate((e) => e === document.activeElement)), say("Escape changes nothing and gives the focus back"));
    refuse = true;
    await choice.click();
    await dialog.getByRole("button", { name: "Change size" }).click();
    await dialog.waitFor({ state: "detached" });
    posts = await took("size");
    ok(posts.length === 1 && posts[0].arg === "900x1600@320" && !(await took("stream")).length, say("a yes sends the display size and no stream settings"), sent);
    ok(!posts[0].targetIds.some((id) => id.includes("#vd") || /iphone/i.test(id)), say("not to iPhones or virtual displays"), posts[0].targetIds);
    ok((await choice.getAttribute("data-display-choice")) && (await $("[data-display-size]").getAttribute("data-display-size")) !== "900x1600@320" && (await text("[data-display-note]")).includes("the phone said no"), say("a refused size is not remembered and says why"), await text("[data-display-note]"));
    refuse = false;
    await choice.click();
    await dialog.getByRole("button", { name: "Change size" }).click();
    await dialog.waitFor({ state: "detached" });
    ok((await $("[data-display-size]").getAttribute("data-display-size")) === "900x1600@320" && (await text("[data-display-note]")).includes("set to 900 × 1600, 320 dpi"), say("a size the phones took is remembered"));
    sent.length = 0;
    await $("[data-display-choice=native]").click();
    ok(!sent.length && (await dialog.innerText()).includes("back to"), say("Reset asks too"));
    await dialog.getByRole("button", { name: "Put back" }).click();
    await dialog.waitFor({ state: "detached" });
    ok((await took("size"))[0]?.arg === "reset" && !(await took("stream")).length, say("and then resets the display only"), sent);
    await $("[data-stream-preset=balanced]").click();
    await page.waitForTimeout(200);

    /* links */
    await $("[data-stream-link=virtual]").click();
    await page.waitForTimeout(400);
    ok(await $("[data-settings-virtual-display]").first().isVisible(), say("the link opens Virtual displays"));
    await context.close();
  }
}
ok(!errors.length, "no errors in the page", errors);
await browser.close();
console.log(failed ? `${failed} failed` : "all good");
process.exit(failed ? 1 : 0);

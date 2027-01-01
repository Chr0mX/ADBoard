#!/usr/bin/env node
/*
 * Presses Pop out in headless Chromium, on the desktop page and in the phone app at 390 px, in a light and a dark theme:
 * in Chromium's own way, and with Safari's own calls made up, as an iPhone has them.
 *
 *   ADBOARD_FORCE_MOCK=1 ADBOARD_MOCK_IOS=1 ADBOARD_VIDEO_SOURCE=testpattern ADBOARD_DATA_DIR=<temp folder> cargo run -p adboard-agent
 *   NEXT_PUBLIC_AGENT_URL=http://127.0.0.1:3848 npm run dev -- --webpack
 *   node scripts/pop-out-check.mjs [--url http://127.0.0.1:3847] [--shots <folder>]
 *
 * Nothing here says that a real iPhone opens the window: see "Pop out" in docs/mobile-app.md for what to try on one.
 */
import { mkdirSync } from "node:fs";
import { createRequire } from "node:module";

const args = {};
process.argv.slice(2).forEach((arg, i, all) => {
  if (arg.startsWith("--")) args[arg.slice(2)] = all[i + 1];
});
const URL_ = args.url ?? "http://127.0.0.1:3847";
if (args.shots) mkdirSync(args.shots, { recursive: true });
const { chromium } = createRequire(import.meta.url)("playwright");

let failed = 0;
const ok = (good, what, seen = "") => {
  if (!good) failed += 1;
  console.log(`${good ? "ok  " : "FAIL"} ${what}${good || seen === "" ? "" : ` (${typeof seen === "string" ? seen : JSON.stringify(seen)})`}`);
};
const IPHONE = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.5 Mobile/15E148 Safari/604.1";
const safari = () => {
  const mode = new WeakMap();
  Object.assign(HTMLVideoElement.prototype, {
    // As WebKit does: no for a video with nothing loaded.
    webkitSupportsPresentationMode(wanted) { return this.readyState >= 1 && wanted === "picture-in-picture"; },
    webkitSetPresentationMode(wanted) {
      if (wanted !== "inline" && !navigator.userActivation.isActive) throw new DOMException("no tap", "NotAllowedError");
      if (this.readyState < 1) throw new DOMException("no metadata", "InvalidStateError");
      mode.set(this, wanted);
      queueMicrotask(() => this.dispatchEvent(new Event("webkitpresentationmodechanged")));
    },
  });
  Object.defineProperty(HTMLVideoElement.prototype, "webkitPresentationMode", { get() { return mode.get(this) ?? "inline"; } });
};

const browser = await chromium.launch();
const errors = [];
const one = async (app, theme, as) => {
  const phone = app === "phone";
  const say = (text) => `[${app} ${theme} ${as}] ${text}`;
  const context = await browser.newContext({ viewport: { width: phone ? 390 : 1440, height: phone ? 844 : 900 }, isMobile: phone, hasTouch: phone, deviceScaleFactor: args.shots ? 2 : 1, ...(as === "webkit" ? { userAgent: IPHONE } : {}) });
  const page = await context.newPage();
  page.setDefaultTimeout(20_000);
  page.on("pageerror", (error) => errors.push(say(error.message)));
  // No phone browser and no Safari has Document Picture-in-Picture; this Chromium has. It gets its own look below.
  if (as !== "document") await page.addInitScript(() => delete window.documentPictureInPicture);
  if (as === "webkit") await page.addInitScript(safari);
  const input = [];
  page.on("request", (r) => /\/api\/(input|device\/command)/.test(r.url()) && !/"(status|info|deviceInfo)"/.test(r.postData() ?? "") && input.push(r.url()));
  // The agent hands one browser's settings to the next, and these run side by side.
  const saved = new Map();
  await page.route("**/api/store/**", (route) => {
    const request = route.request();
    const headers = { "access-control-allow-origin": URL_, "access-control-allow-credentials": "true" };
    if (request.method() === "PUT") {
      saved.set(request.url(), { rev: (saved.get(request.url())?.rev ?? 1_000_000) + 1, value: request.postDataJSON().value });
      return route.fulfill({ json: { rev: saved.get(request.url()).rev }, headers });
    }
    return request.method() === "GET" && saved.has(request.url()) ? route.fulfill({ json: saved.get(request.url()), headers }) : route.continue();
  });
  let hold = true;
  await page.routeWebSocket(/\/ws\/devices\/[^/]+\/video/, async (ws) => {
    while (hold) await new Promise((resolve) => setTimeout(resolve, 50));
    ws.connectToServer();
  }).catch(() => {});
  await page.goto(`${URL_}${phone ? "/m/control/" : "/"}`, { waitUntil: "domcontentloaded", timeout: 60_000 });
  // The agent's settings arrive some time after the page, and would undo this.
  const isDark = () => page.evaluate(() => document.documentElement.classList.contains("dark"));
  for (let i = 0, right = 0; i < 20 && right < 3; i += 1) {
    await page.waitForTimeout(400);
    right = (await isDark()) === (theme === "dark") ? right + 1 : 0;
    if (right > 1) continue;
    await page.evaluate((mode) => {
      for (const [key, newValue] of [["adboard-theme-mode", mode], ["adboard-m-grid-view", "0"]]) {
        localStorage.setItem(key, newValue);
        dispatchEvent(new StorageEvent("storage", { key, newValue }));
      }
    }, theme);
  }
  ok((await page.evaluate(() => document.documentElement.classList.contains("dark"))) === (theme === "dark"), say("the theme is on"));
  ok(!(await page.locator("[data-touch-screen-tile]").count()), say("one big picture"));
  if (!phone) await page.locator("[data-more-tools]:visible").click();
  const button = page.locator(phone ? "[data-pop-out-button]" : "#pc-more-tools [data-pip-toggle]");
  await button.waitFor();
  // A finger on the phone: a mouse would hover over the picture on its way, and that goes to the phone.
  const press = async (l) => {
    if (!phone && l === button && !(await button.isVisible())) await page.locator("[data-more-tools]:visible").click();
    await (phone ? l.tap() : l.click());
  };
  const text = async (l) => (await l.innerText()).replace(/\s+/g, " ");
  const shot = (name) => args.shots && page.screenshot({ path: `${args.shots}/${app}-${theme}-${as}-${name}.png` });
  ok((await button.isDisabled()) && /no picture yet/i.test(await text(button)), say("waits for the first picture and says so"), await text(button));
  await shot("waiting");
  hold = false;
  await page.waitForFunction((s) => !document.querySelector(s)?.disabled, phone ? "[data-pop-out-button]" : "#pc-more-tools [data-pip-toggle]");
  const box = await button.boundingBox();
  if (phone) ok(box.height >= 44 && box.width >= 44, say("44 px"), box);
  ok(/^Pop out .*: \S/.test(await button.getAttribute("aria-label")), say("its name has the phone's"), await button.getAttribute("aria-label"));
  const flat = async (when) => ok((await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth && [...document.querySelectorAll("[data-pop-out-button], [data-pop-out-notice], [data-pop-out-notice] *")].every((e) => e.getBoundingClientRect().right <= innerWidth + 1))), say(`nothing past the edge, ${when}`));
  await flat("before");
  input.length = 0;
  await page.waitForTimeout(600);
  await press(button);
  const notice = page.locator("[data-pop-out-notice]");
  if (as === "document") {
    await page.waitForTimeout(800);
    const wins = await page.evaluate(() => ({ open: !!window.documentPictureInPicture?.window, canvas: window.documentPictureInPicture?.window?.document.querySelector("canvas")?.width ?? 0 }));
    ok(wins.open && wins.canvas > 0 && (await button.getAttribute("aria-pressed")) === "true" && !(await notice.count()), say("Chrome's own window opens as before, and is not called view-only"), wins);
    return context.close();
  }
  await notice.waitFor();
  const state = await notice.getAttribute("data-pop-out-notice");
  ok(state === "active", say("it floats"), await text(notice));
  await shot("active");
  if (state === "active") {
    ok((await button.getAttribute("aria-pressed")) === "true" && /Exit pop out/.test(await text(button)), say("the button now ends it"));
    const said = await text(notice);
    ok(/View-only window/.test(said) && /may pause/.test(said) === (as === "webkit"), say("says what the window is"), said);
    const video = () => page.evaluate(() => { const v = document.querySelector("[data-pip-video]"); const c = document.createElement("canvas"); [c.width, c.height] = [8, 8]; const x = c.getContext("2d"); x.drawImage(v, 0, 0, 8, 8); return { w: v.videoWidth, h: v.videoHeight, lit: x.getImageData(0, 0, 8, 8).data.some((n, i) => i % 4 < 3 && n > 40), at: v.currentTime }; });
    const a = await video();
    await page.waitForTimeout(900);
    const b = await video();
    ok(a.w > 0 && b.lit && b.at > a.at, say("the video behind it has the phone's picture and runs"), { a, b });
    await flat("while it floats");
    const size = await notice.locator("button").evaluateAll((all) => all.map((e) => e.getBoundingClientRect().height));
    if (phone) ok(size.every((h) => h >= 44), say("the message's buttons are 44 px"), size);
    await press(notice.getByRole("button", { name: /^Exit pop out/ }));
    await notice.waitFor({ state: "detached" });
    ok((await button.getAttribute("aria-pressed")) === "false", say("Exit closes it"));
    await press(button);
    await notice.waitFor();
    // Closed from the window itself.
    await page.evaluate(() => { const v = document.querySelector("[data-pip-video]"); if (v.webkitPresentationMode === "picture-in-picture") v.webkitSetPresentationMode("inline"); else void document.exitPictureInPicture(); });
    await notice.waitFor({ state: "detached" });
    ok(true, say("closing the window itself is noticed"));
    if (phone) {
      await press(button);
      await notice.waitFor();
      const other = /: S24/.test(await button.getAttribute("aria-label")) ? "s23" : "s24";
      await press(page.locator(`[data-m-strip-phone=${other}]`));
      await notice.waitFor({ state: "detached" });
      ok((await page.locator("[data-pip-video]").count()) <= 1, say("another phone closes it"));
      await page.waitForFunction((name) => document.querySelector("[data-pop-out-button]")?.getAttribute("aria-label")?.includes(name), other.toUpperCase());
      await page.evaluate(() => { localStorage.setItem("adboard-m-grid-view", "1"); dispatchEvent(new StorageEvent("storage", { key: "adboard-m-grid-view", newValue: "1" })); });
      await page.locator("[data-touch-screen-tile]").first().waitFor();
      await page.waitForFunction(() => !document.querySelector("[data-pop-out-button]")?.disabled);
      await page.waitForTimeout(700);
      await press(button);
      await notice.waitFor();
      ok((await notice.getAttribute("data-pop-out-notice")) === "active", say("from the grid too"), await text(notice));
      await shot("grid");
      await page.evaluate(() => { localStorage.setItem("adboard-m-grid-view", "0"); dispatchEvent(new StorageEvent("storage", { key: "adboard-m-grid-view", newValue: "0" })); });
    }
  }
  ok(!input.length, say("nothing was sent to a phone"), input);
  await context.close();
};
await one("desktop", "dark", "document").catch((error) => ok(false, "[desktop document]", error.message.slice(0, 400)));
for (const as of ["chromium", "webkit"]) await Promise.all(["desktop", "phone"].flatMap((app) => ["dark", "light"].map((theme) => one(app, theme, as).catch((error) => ok(false, `[${app} ${theme} ${as}]`, error.message.slice(0, 400))))));
ok(!errors.length, "no errors in the page", errors);
await browser.close();
console.log(failed ? `${failed} failed` : "all good");
process.exit(failed ? 1 : 0);

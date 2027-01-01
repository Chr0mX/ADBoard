#!/usr/bin/env node
/*
 * Presses Pop out in headless Chromium, on the desktop page and in the phone app at 390 px, in a light and a dark theme:
 * in Chromium's own way, and with Safari's own calls made up, as an iPhone has them. Also the way from the Home Screen app to
 * Safari, over plain http, where only the address is given.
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
const homeScreen = () => {
  // What iOS does in a Home Screen app: the calls are there, and the answer is no.
  Object.defineProperty(navigator, "standalone", { value: true });
  HTMLVideoElement.prototype.webkitSupportsPresentationMode = () => false;
};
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
    if (i > 1 && right > 1) continue;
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
  // In the phone app it is in Tools, a rail or a bottom panel, which fold to a key at the side.
  const where = phone ? ":is([data-tools-layout], [data-tools-list]) [data-pip-toggle]" : "#pc-more-tools [data-pip-toggle]";
  const button = page.locator(where);
  const hideTools = () => page.evaluate(() => dispatchEvent(new Event("pc-float-minimize")));
  const showTools = async () => {
    if (!phone) return;
    await page.waitForTimeout(300); // Tools fold by themselves once the window is open
    if (await button.count()) return;
    const key = page.locator("[data-tools-side-key]");
    if (await key.count()) await key.tap();
    await page.waitForTimeout(200);
    const view = page.locator("[data-tools-group=view]"); // the rail; the bottom panel shows every tool
    if (!(await button.count()) && (await view.count())) await view.tap();
  };
  if (phone) await page.locator("[data-tools-side-key], [data-tools-layout]").first().waitFor();
  await showTools();
  await button.waitFor();
  // A finger on the phone: a mouse would hover over the picture on its way, and that goes to the phone.
  const press = async (l) => {
    if (l === button) await showTools();
    if (!phone && l === button && !(await button.isVisible())) await page.locator("[data-more-tools]:visible").click();
    await (phone ? l.tap() : l.click());
  };
  const text = async (l) => (await l.innerText()).replace(/\s+/g, " ");
  const shot = (name) => args.shots && page.screenshot({ path: `${args.shots}/${app}-${theme}-${as}-${name}.png` });
  ok((await button.isDisabled()) && /no picture yet/i.test(await button.getAttribute("aria-label")), say("waits for the first picture and says so"), await button.getAttribute("aria-label"));
  ok((await page.locator("[data-pip-toggle], [data-taskbar-tool=pip]").count()) === 1, say("there is one of it"));
  await shot("waiting");
  hold = false;
  await page.waitForFunction((s) => !document.querySelector(s)?.disabled, where);
  const box = await button.boundingBox();
  if (phone) ok(box.height >= 44 && box.width >= 44, say("44 px"), box);
  ok(/^Pop out .*: \S/.test(await button.getAttribute("aria-label")), say("its name has the phone's"), await button.getAttribute("aria-label"));
  const flat = async (when) => ok((await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth && [...document.querySelectorAll("[data-pip-toggle], [data-pop-out-notice], [data-pop-out-notice] *")].every((e) => e.getBoundingClientRect().right <= innerWidth + 1))), say(`nothing past the edge, ${when}`));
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
    if (phone) {
      const seen = await notice.evaluate((e) => { const b = e.getBoundingClientRect(); return e.contains(document.elementFromPoint(b.left + b.width / 3, b.top + b.height / 2)); });
      ok(seen, say("nothing lies over the message"));
      await showTools();
    }
    ok((await button.getAttribute("aria-pressed")) === "true" && /^Exit pop out/.test(await button.getAttribute("aria-label")), say("the button now ends it"));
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
    await hideTools();
    await press(notice.getByRole("button", { name: /^Exit pop out/ }));
    await notice.waitFor({ state: "detached" });
    await showTools();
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
      await showTools();
      const other = /: S24/.test(await button.getAttribute("aria-label")) ? "s23" : "s24";
      await press(page.locator(`[data-m-strip-phone=${other}]`));
      await notice.waitFor({ state: "detached" });
      ok((await page.locator("[data-pip-video]").count()) <= 1, say("another phone closes it"));
      await showTools();
      await page.waitForFunction((name) => document.querySelector("[data-pip-toggle]")?.getAttribute("aria-label")?.includes(name), other.toUpperCase());
      await page.evaluate(() => { localStorage.setItem("adboard-m-grid-view", "1"); dispatchEvent(new StorageEvent("storage", { key: "adboard-m-grid-view", newValue: "1" })); });
      await page.locator("[data-touch-screen-tile]").first().waitFor();
      await showTools();
      await page.waitForFunction(() => !document.querySelector("[data-pip-toggle]")?.disabled);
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
/** From the Home Screen app to Safari: the address it gives, then the large button there. */
const handover = async (theme) => {
  const say = (text) => `[home screen ${theme}] ${text}`;
  const fresh = async (installed) => {
    const context = await browser.newContext({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true, colorScheme: theme, userAgent: IPHONE, deviceScaleFactor: args.shots ? 2 : 1 });
    await context.addInitScript(() => delete window.documentPictureInPicture);
    await context.addInitScript(safari);
    if (installed) await context.addInitScript(homeScreen);
    const page = await context.newPage();
    page.setDefaultTimeout(20_000);
    page.on("pageerror", (error) => errors.push(say(error.message)));
    // A browser of its own: nothing saved on the agent, only this theme.
    await page.route("**/api/store/**", (route) => route.fulfill({ json: route.request().method() === "PUT" ? { rev: 1 } : { rev: 0, value: null }, headers: { "access-control-allow-origin": URL_, "access-control-allow-credentials": "true" } }));
    await context.addInitScript((mode) => localStorage.setItem("adboard-theme-mode", mode), theme);
    return page;
  };
  const shot = (page, name) => args.shots && page.screenshot({ path: `${args.shots}/handover-${theme}-${name}.png` });
  const app = await fresh(true);
  await app.goto(`${URL_}/m/control/`, { waitUntil: "domcontentloaded", timeout: 60_000 });
  await app.locator("[data-m-strip-phone=s23]").tap();
  await app.waitForTimeout(1500);
  const tool = app.locator(":is([data-tools-layout], [data-tools-list]) [data-pip-toggle]");
  if (!(await tool.count())) {
    const key = app.locator("[data-tools-side-key]");
    if (await key.count()) await key.tap();
    await app.waitForTimeout(200);
    const view = app.locator("[data-tools-group=view]");
    if (!(await tool.count()) && (await view.count())) await view.tap();
  }
  await tool.tap();
  const notice = app.locator("[data-pop-out-notice=error]");
  await notice.waitFor();
  const said = (await notice.innerText()).replace(/\s+/g, " ");
  const address = /https?:\S+popout=\S+/.exec(said)?.[0] ?? "";
  ok(/does not allow Pop out in installed apps/.test(said) && address.endsWith("popout=s23"), say("says why and gives the address"), said);
  ok(await app.evaluate(() => document.documentElement.scrollWidth <= innerWidth), say("nothing past the edge"));
  await shot(app, "app");
  await app.context().close();

  const tab = await fresh(false);
  await tab.goto(address, { waitUntil: "domcontentloaded", timeout: 60_000 });
  const prompt = tab.locator("[data-pop-out-prompt=ready]");
  await prompt.waitFor();
  ok((await tab.evaluate(() => document.documentElement.classList.contains("dark"))) === (theme === "dark"), say("the theme is on"));
  await shot(tab, "safari");
  const big = prompt.getByRole("button", { name: /^Pop out .*: S23$/ });
  const box = await big.boundingBox();
  ok(box.width > 300 && box.height > 170, say("Safari shows one large button for the same phone"), box);
  ok(!(await tab.evaluate(() => location.search)), say("a reload does not ask again"));
  await big.tap();
  await tab.locator("[data-pop-out-notice=active]").waitFor();
  ok(!(await tab.locator("[data-pop-out-prompt]").count()), say("one tap floats it and the button goes"));
  await tab.goto(`${URL_}/m/control/?popout=nobody`, { waitUntil: "domcontentloaded" });
  await tab.locator("[data-pop-out-prompt=missing]").waitFor();
  await tab.getByRole("button", { name: "Close", exact: true }).tap();
  ok(!(await tab.locator("[data-pop-out-prompt]").count()), say("a phone that is not there is said, and closes"));
  await tab.context().close();
};
await Promise.all(["dark", "light"].map((theme) => handover(theme).catch((error) => ok(false, `[home screen ${theme}]`, error.message.slice(0, 500)))));
await one("desktop", "dark", "document").catch((error) => ok(false, "[desktop document]", error.message.slice(0, 400)));
for (const as of ["chromium", "webkit"]) await Promise.all(["desktop", "phone"].flatMap((app) => ["dark", "light"].map((theme) => one(app, theme, as).catch((error) => ok(false, `[${app} ${theme} ${as}]`, error.message.slice(0, 400))))));
ok(!errors.length, "no errors in the page", errors);
await browser.close();
console.log(failed ? `${failed} failed` : "all good");
process.exit(failed ? 1 : 0);

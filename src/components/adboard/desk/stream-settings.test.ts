import "../../../lib/testing/tsx-loader.mjs";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

/* Draws Settings → Stream to HTML. Clicks, keys, refusals and the layout are in scripts/stream-settings-check.mjs. */

const storage = new Map<string, string>();
const localStorage = { getItem: (k: string) => storage.get(k) ?? null, setItem: (k: string, v: string) => void storage.set(k, v), removeItem: (k: string) => void storage.delete(k) };
Object.assign(globalThis, { localStorage, window: { localStorage, location: { origin: "http://adboard.test", pathname: "/" }, addEventListener() {}, removeEventListener() {}, setTimeout, setInterval: () => 0, clearInterval() {}, clearTimeout } });

const { createElement: h } = await import("react");
const { renderToStaticMarkup: draw } = await import("react-dom/server");
const { DeskProvider } = await import("./desk-context");
const { StreamSettings, streamTargets } = await import("./stream-settings");
const { CustomStreamFields } = await import("@/components/adboard/custom-stream-fields");
const { ScrcpyOptions } = await import("@/components/adboard/scrcpy-options");

/* eslint-disable @typescript-eslint/no-explicit-any -- the sample phones hold only what this page reads */
const phone = (name: string, extra: Record<string, unknown> = {}): any => ({ id: name.toLowerCase(), name, serial: name.toUpperCase(), status: "online", resolution: { width: 1080, height: 2400 }, access: { level: "admin", source: { kind: "global" } }, ...extra });
const level = (l: string) => ({ access: { level: l, source: { kind: "phone" } } });
const S24 = phone("S24");
const NOTE8 = phone("Note8", { resolution: { width: 900, height: 1600 } });
const OFF = phone("S9", { status: "offline" });
const IPHONE = phone("iPhone 15", { platform: "ios" });
const VIRTUAL = phone("S24 virtual", { id: "s24#vd1", serial: "S24#vd1" });

const desk = (devices: any[], targets: any[], child: any) =>
  draw(h(DeskProvider, { value: { devices, targets, activeDevice: targets[0] ?? null, sessions: new Map(), lastSeen: {}, open() {}, selectDevice() {} } as any, children: child }));
const page = (devices: any[], targets = [devices[0]]) => desk(devices, targets, h(StreamSettings));
const text = (html: string) => html.replace(/<[^>]+>/g, " ").replace(/&#x27;/g, "'").replace(/&amp;/g, "&").replace(/\s+/g, " ");
const card = (html: string, name: string) => {
  const from = html.indexOf(`data-stream-card="${name}"`);
  const next = html.indexOf("data-stream-card=", from + 20);
  return html.slice(html.lastIndexOf("<section", from), next < 0 ? undefined : html.lastIndexOf("<section", next));
};
const fields = (applied: object, inUse = true) => draw(h(CustomStreamFields, { applied: applied as any, inUse, onApply: async () => true, onDiscard() {} }));

test("the live video and the phones' display are two cards that say whom they change", () => {
  storage.clear();
  const html = page([S24, NOTE8]);
  assert.deepEqual([...html.matchAll(/data-stream-card="(\w+)"/g)].map((m) => m[1]), ["video", "display", "power", "clipboard"]);
  const video = text(card(html, "video"));
  const display = text(card(html, "display"));
  assert.match(video, /Stream only · restarts video · per agent/);
  assert.match(display, /Changes every online Android phone · wm size \/ wm density/);
  assert.doesNotMatch(video, /wm size|Quiet Mode/);
  assert.doesNotMatch(display, /H\.264|Stay awake/);
  assert.match(text(html), /Your phones' screens and app layouts do not change/);
});

test("nothing is called just Size, and 0 is the phone's own size", () => {
  const html = page([S24]) + fields({ maxSize: 0, videoBitRate: 4_000_000, maxFps: 30 });
  assert.doesNotMatch(html, />\s*(Size|Resolution|Max size px|Size on all phones)\s*</);
  const said = text(html);
  assert.match(said, /Max stream resolution/);
  assert.match(said, /0 = match phone's current size/);
  assert.match(said, /Phone display size & DPI/);
  // The panel beside the picture says it the same way.
  const compact = text(desk([S24], [S24], h(ScrcpyOptions, { targetIds: ["s24"], serial: "S24" })));
  assert.match(compact, /Stream resolution/);
  assert.match(compact, /Original \(phone's current size\)/);
  assert.match(compact, /Phone display size & DPI, all phones/);
  assert.doesNotMatch(compact, /Size on all phones|Quality/);
});

test("every radio group and button has a name of its own", () => {
  const html = page([S24, NOTE8]) + fields({ maxSize: 720, videoBitRate: 1_000_000, maxFps: 15 }, false);
  const names = [...html.matchAll(/<button([^>]*)>([\s\S]*?)<\/button>/g)].map(([, attributes, inner]) => /aria-label="([^"]+)"/.exec(attributes)?.[1] ?? text(inner).trim());
  assert.equal(new Set(names).size, names.length, names.join("\n"));
  assert.ok(!names.includes("Apply") && !names.includes("Reset"));
  const groups = [...html.matchAll(/role="radiogroup" aria-label="([^"]+)"/g)].map((m) => m[1]);
  assert.deepEqual(groups, ["Stream preset", "Stream codec", "Phone display size &amp; DPI of all online Android phones"]);
});

test("the display card names the phones it changes and what it leaves out", () => {
  storage.clear();
  const display = text(card(page([S24, NOTE8, OFF, IPHONE, VIRTUAL, phone("Lab", level("control"))]), "display"));
  assert.match(display, /2 online Android phones will change: S24 \(1080 × 2400\), Note8 \(900 × 1600\)\./);
  assert.match(display, /Not changed \(1\): iPhone 15, an iPhone's size cannot be changed/);
  assert.match(display, /Not changed \(1\): S24 virtual, keeps the size it was made with/);
  assert.match(display, /Not changed \(1\): Lab, needs Full Admin/);
  assert.doesNotMatch(display, /S9/);
});

test("Custom waits for Apply: nothing to apply until a value differs from what is in use", () => {
  const values = { maxSize: 720, videoBitRate: 1_000_000, maxFps: 15 };
  const apply = (html: string) => /<button type="submit"[^>]*>/.exec(html)?.[0] ?? "";
  assert.match(apply(fields(values)), / disabled=""/);
  assert.doesNotMatch(text(fields(values)), /Unsaved/);
  assert.doesNotMatch(apply(fields(values, false)), / disabled=""/);
  assert.match(text(fields(values, false)), /Unsaved changes: Apply to restart streams/);
  // A value saved by an older version that is out of range now.
  assert.match(fields({ ...values, maxSize: 50 }, false), /aria-invalid="true"/);
  assert.match(apply(fields({ ...values, maxSize: 50 }, false)), / disabled=""/);
});

test("stream settings go to online Android phones this person is Full Admin of", () => {
  const { phones, skipped } = streamTargets([S24, OFF, IPHONE, VIRTUAL, phone("Lab", level("view"))]);
  assert.deepEqual(phones.map((p) => p.name), ["S24"]);
  assert.deepEqual(skipped.map((s) => s.name), ["S9", "iPhone 15", "S24 virtual", "Lab"]);
});

test("without Full Admin nothing can be changed", () => {
  for (const l of ["view", "control"]) {
    storage.clear();
    const html = page([phone("Lab", level(l))]);
    for (const name of ["video", "display"]) {
      const radios = [...card(html, name).matchAll(/<button[^>]*role="radio"[^>]*>/g)].map((m) => m[0]);
      assert.ok(radios.length > 0 && radios.every((radio) => / disabled=""/.test(radio)), `${l} ${name}`);
    }
    for (const attribute of ["data-scrcpy-audio", "data-scrcpy-screen", "data-scrcpy-stay-awake", "data-scrcpy-quiet"]) {
      const input = [...html.matchAll(/<input[^>]*>/g)].find(([tag]) => tag.includes(attribute))?.[0] ?? "";
      assert.match(input, / disabled=""/, `${l} ${attribute}`);
    }
    // How this browser plays video is everyone's own choice.
    assert.doesNotMatch([...html.matchAll(/<input[^>]*>/g)].find(([tag]) => tag.includes("data-stream-hevc"))?.[0] ?? "", / disabled=""/);
  }
});

test("the desktop and the phone app draw the same component", () => {
  for (const file of ["./settings-desktop.tsx", "./settings-panel.tsx"]) assert.match(readFileSync(new URL(file, import.meta.url), "utf8"), /<StreamSettings/, file);
  assert.match(readFileSync(new URL("../../adboard-m/mobile-app.tsx", import.meta.url), "utf8"), /<SettingsPanel \/>/);
});

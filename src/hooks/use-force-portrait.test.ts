import "../lib/testing/tsx-loader.mjs";
import assert from "node:assert/strict";
import { beforeEach, test } from "node:test";

const storage = new Map<string, string>();
const localStorage = { getItem: (k: string) => storage.get(k) ?? null, setItem: (k: string, v: string) => void storage.set(k, v), removeItem: (k: string) => void storage.delete(k) };
Object.assign(globalThis, { localStorage, window: { localStorage, location: { origin: "http://adboard.test", pathname: "/" }, addEventListener() {}, removeEventListener() {}, setTimeout, setInterval: () => 0, clearInterval() {}, clearTimeout } });

const { createElement: h } = await import("react");
const { renderToStaticMarkup: draw } = await import("react-dom/server");
const { devicesClient } = await import("@/lib/api/client");
const { changePortrait, portraitOf, readPortrait } = await import("./use-force-portrait");
const { parsePortrait, portraitTargets, summarizePortrait } = await import("@/lib/devices/force-portrait");
const { ForcePortraitBatch, ForcePortraitControl, PortraitQuestion } = await import("@/components/adboard/force-portrait");
const { TASKBAR_TOOL_IDS, MAX_TASKBAR_PINS } = await import("@/lib/ui/taskbar-pins");

/* eslint-disable @typescript-eslint/no-explicit-any -- the sample phones hold only what this reads */
const phone = (id: string, extra: object = {}): any => ({ id, name: id.toUpperCase(), serial: `SER-${id}`, status: "online", access: { level: "admin", source: { kind: "global" } }, ...extra });
const level = (l: string) => ({ access: { level: l, source: { kind: "phone" } } });
const A = phone("a");
const B = phone("b");
const IPHONE = phone("i", { platform: "ios" });
const DISPLAY = phone("v", { serial: "SER-a#vd1" });
const OFFLINE = phone("o", { status: "offline" });

const answer = (mode: string, extra = "") => `${mode === "off" ? "off" : "on"}\nmode: ${mode}\nuser_rotation: 0\nauto_rotate: off\nstrict: ${extra ? "unsupported" : "supported"}\nsaved: yes${extra ? `\nnote: ${extra}` : ""}`;
/** What each phone really has; `refuses` and `basic` (no Strict) decide how it takes a change. */
let real: Record<string, string>;
let refuses: Set<string>;
let basic: Set<string>;
let asked: Array<{ ids: string[]; arg?: string; arg2?: string }>;
const NO_STRICT = "Strict is not supported on this phone (Unknown command: fixed-to-user-rotation). The standard lock is on.";
beforeEach(() => {
  [real, refuses, basic, asked] = [{ a: "off", b: "off" }, new Set(), new Set(), []];
  (devicesClient as any).runCommand = async (phones: any[], op: string, arg?: string, arg2?: string) => {
    assert.equal(op, "forcePortrait");
    asked.push({ ids: phones.map((p) => p.id), arg, arg2 });
    return {
      results: phones.map(({ id, name }) => {
        if (arg !== "status" && refuses.has(id)) return { deviceId: id, deviceName: name, ok: false, error: "the phone refused user_rotation: Permission denial" };
        const noStrict = arg2 === "strict" && basic.has(id);
        if (arg !== "status") real[id] = arg === "off" ? "off" : noStrict ? "lock" : arg2!;
        return { deviceId: id, deviceName: name, ok: true, output: answer(real[id], noStrict ? NO_STRICT : "") };
      }),
    };
  };
});

test("an answer is read by its first line and its mode, and anything else is no answer", () => {
  assert.deepEqual(parsePortrait(answer("strict")), { mode: "strict", strictSupported: true, note: "" });
  assert.deepEqual(parsePortrait(answer("lock", "why: because")), { mode: "lock", strictSupported: false, note: "why: because" });
  assert.equal(parsePortrait("off\nmode: off")?.mode, "off");
  for (const odd of ["", null, undefined, "error: closed", "rotated (mock phone)"]) assert.equal(parsePortrait(odd), null);
});

test("a refused change puts the switch back to what the phone has, with the reason", async () => {
  await readPortrait([A]);
  refuses.add("a");
  const { note } = await changePortrait([A], "lock");
  assert.equal(portraitOf("a")?.mode, "off");
  assert.match(note, /Force portrait did not change on A: the phone refused user_rotation: Permission denial/);
  assert.doesNotMatch(note, /is on/);
  assert.equal(asked.at(-1)?.arg, "status", "the phone is asked what is true");
});

test("one phone of two refuses: each keeps its own state and the refusal is named", async () => {
  await readPortrait([A, B]);
  refuses.add("b");
  const { note } = await changePortrait([A, B], "strict");
  assert.deepEqual([portraitOf("a")?.mode, portraitOf("b")?.mode], ["strict", "off"]);
  assert.match(note, /did not change on B: .* · Force portrait is on for the others: strict/);
  const both = summarizePortrait([portraitOf("a"), portraitOf("b")]);
  assert.equal(both.on, false);
  assert.equal(both.mixed, "On for 1 of 2 phones");
});

test("Strict where Android has none: the lock is on, Strict is off, and the reason is said", async () => {
  basic.add("a");
  const { note } = await changePortrait([A], "strict");
  assert.equal(note, `A: ${NO_STRICT}`);
  const now = summarizePortrait([portraitOf("a")]);
  assert.deepEqual([now.on, now.strict, now.strictSupported], [true, false, false]);
});

test("a failed request changes nothing shown and says why", async () => {
  await changePortrait([A], "lock");
  const works = devicesClient.runCommand;
  (devicesClient as any).runCommand = async () => {
    throw new Error("agent unreachable");
  };
  const { note } = await changePortrait([A], "off");
  devicesClient.runCommand = works;
  assert.match(note, /did not change: agent unreachable/);
  assert.equal(portraitOf("a")?.mode, "lock");
});

test("a read that began before a change does not undo it", async () => {
  await changePortrait([A], "off");
  const works = devicesClient.runCommand;
  let release = () => {};
  (devicesClient as any).runCommand = (phones: any[], op: string, arg: string, arg2: string) =>
    arg === "status" ? new Promise((resolve) => (release = () => resolve({ results: [{ deviceId: "a", ok: true, output: answer("off") }] }))) : (works as any)(phones, op, arg, arg2);
  const slow = readPortrait([A]);
  await changePortrait([A], "lock");
  release();
  await slow;
  assert.equal(portraitOf("a")?.mode, "lock");
});

test("iPhones, virtual displays, offline phones and other people's phones are never asked", async () => {
  const chosen = [A, IPHONE, DISPLAY, OFFLINE, phone("lab", level("control"))];
  await changePortrait(chosen, "lock");
  assert.ok(asked.every(({ ids }) => ids.join() === "a"));
  assert.equal(portraitTargets(chosen).leftOut, "Skipped: 1 iPhone, 1 virtual display, 1 offline phone, 1 phone you are not Full Admin of.");
  assert.equal(portraitTargets([A]).leftOut, null);
  asked = [];
  for (const l of ["view", "control"]) assert.match((await changePortrait([phone("lab", level(l))], "lock")).note, /Full Admin/);
  assert.deepEqual(asked, []);
});

const text = (html: string) => html.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ");
const model = (extra: object = {}): any => ({ shown: true, available: true, on: false, strict: false, strictSupported: true, mixed: "", busy: false, note: null, names: "A", set() {}, ...extra });

test("the question names the phones it changes and counts what it skips", () => {
  const said = text(draw(h(PortraitQuestion, { chosen: [A, B, IPHONE, DISPLAY], mode: "strict" })));
  assert.match(said, /A, B/);
  assert.match(said, /Skipped: 1 iPhone, 1 virtual display\./);
  assert.match(said, /landscape apps and games too/);
  assert.match(text(draw(h(PortraitQuestion, { chosen: [A, B], mode: "off" }))), /gets back the rotation it had before/);
});

test("without an Android phone of its own there is no switch, and without Full Admin it is off", () => {
  for (const look of ["switches", "toggles"] as const) {
    assert.equal(draw(h(ForcePortraitControl, { portrait: model({ shown: false }), look })), "");
    const on = draw(h(ForcePortraitControl, { portrait: model({ on: true }), look }));
    assert.match(on, /aria-label="Force portrait: A"/);
    assert.match(on, /data-force-portrait-strict/);
    assert.match(text(on), /Standard locks auto-rotate upright\. Strict also forces landscape-only apps upright/);
    assert.match(draw(h(ForcePortraitControl, { portrait: model({ available: false }), look })), / disabled=""/);
  }
  const batch = (chosen: any[]) => draw(h(ForcePortraitBatch, { chosen, onRows() {} }));
  assert.equal(batch([A]).match(/ disabled=""/g), null);
  assert.equal(batch([phone("lab", level("control"))]).match(/ disabled=""/g)?.length, 2);
});

test("Force portrait is a lasting setting and, like Stay awake, no taskbar pin: the limit stays", () => {
  assert.equal(MAX_TASKBAR_PINS, 19);
  assert.ok(!TASKBAR_TOOL_IDS.some((id) => /portrait|awake/i.test(id)));
});

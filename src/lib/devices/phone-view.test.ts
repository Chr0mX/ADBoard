import assert from "node:assert/strict";
import test from "node:test";
import { NO_GROUP } from "../access/access-core.ts";
import type { Device } from "./types.ts";
import { isVirtualKey } from "./virtual-display.ts";
import {
  DEFAULT_VIEW,
  WITHOUT_GROUP,
  filterCount,
  kindOf,
  parseView,
  phoneSections,
  serializeView,
  shownPhones,
  tileOrder,
  usableView,
  viewChoices,
  withoutFilters,
  type PhoneView,
} from "./phone-view.ts";

const lab = { id: "g-lab", name: "Lab", color: "#4aa3ff" };
const farm = { id: "g-farm", name: "Farm", color: "#35c28a" };

function phone(id: string, more: Partial<Device> = {}): Device {
  return {
    id,
    name: id,
    model: "SM-S926B",
    androidVersion: "15",
    serial: `SER-${id}`,
    connection: "usb",
    status: "online",
    battery: 50,
    temperatureC: null,
    resolution: { width: 1080, height: 2340 },
    fps: null,
    bitrateMbps: null,
    latencyMs: null,
    host: "desk",
    hostId: "h1",
    wallpaperHue: 0,
    ...more,
  };
}

const FLEET: Device[] = [
  phone("Phone 10", { battery: 80, groups: [lab, farm], tags: ["Arena"] }),
  phone("Phone 2", { battery: 12, groups: [lab], serial: "192.168.1.42:5555", connection: "network" }),
  phone("Pixel", { model: "Pixel 8", modelName: "Google Pixel 8", status: "offline", battery: null, host: "garage", hostId: "h2" }),
  phone("Work iPhone", { platform: "ios", model: "iPhone17,1", status: "unauthorized", notes: "spare cable" }),
  phone("Phone 2 (virtual 1)", { serial: "192.168.1.42:5555#vd1" }),
  phone("Old", { status: "stale", battery: 3 }),
];
const names = (list: readonly Device[]) => list.map((p) => p.name);
const view = (patch: Partial<PhoneView>): PhoneView => ({ ...DEFAULT_VIEW, ...patch });
const shown = (patch: Partial<PhoneView>, search = "", tags = {}) => names(shownPhones(FLEET, view(patch), search, tags));

test("with nothing chosen it is the very same list, so tiles and cards do not render again", () => {
  assert.equal(shownPhones(FLEET, DEFAULT_VIEW), FLEET);
  assert.equal(tileOrder(FLEET, "auto"), FLEET);
});

test("the values shared with other files are the same", () => {
  assert.equal(WITHOUT_GROUP, NO_GROUP);
  for (const serial of ["R5CR", "R5CR#vd1", "R5CR#vd0", "a:5555#vd12"]) assert.equal(kindOf({ serial }) === "display", isVirtualKey(serial), serial);
});

test("search finds name, model, serial, address, computer, group, tag and note; every word has to match", () => {
  assert.deepEqual(shown({}, "PHONE 10"), ["Phone 10"]);
  assert.deepEqual(shown({}, "google"), ["Pixel"]);
  assert.deepEqual(shown({}, "192.168.1.42"), ["Phone 2", "Phone 2 (virtual 1)"]);
  assert.deepEqual(shown({}, "garage"), ["Pixel"]);
  assert.deepEqual(shown({}, "farm arena"), ["Phone 10"]);
  assert.deepEqual(shown({}, "spare"), ["Work iPhone"]);
  assert.deepEqual(shown({}, "farm pixel"), []);
  assert.deepEqual(shown({}, "nightly", { Pixel: ["Nightly"] }), ["Pixel"]);
});

test("each filter narrows, and together they narrow further", () => {
  assert.deepEqual(shown({ status: "offline" }), ["Pixel"]);
  assert.deepEqual(shown({ status: "stale" }), ["Old"]);
  assert.deepEqual(shown({ platform: "ios" }), ["Work iPhone"]);
  assert.equal(shown({ platform: "android" }).length, 5, "a phone without a platform is an Android phone");
  assert.deepEqual(shown({ kind: "display" }), ["Phone 2 (virtual 1)"]);
  assert.deepEqual(shown({ host: "h2" }), ["Pixel"]);
  assert.deepEqual(shown({ group: "g-farm" }), ["Phone 10"]);
  assert.deepEqual(shown({ group: "none", status: "online" }), ["Phone 2 (virtual 1)"]);
  assert.deepEqual(shown({ tag: "arena" }), ["Phone 10"]);
  assert.deepEqual(shown({ group: "g-lab" }, "42"), ["Phone 2"]);
  assert.equal(filterCount(view({ group: "g-lab", tag: "arena", sort: "name", groupBy: "status" })), 2);
  assert.deepEqual(withoutFilters(view({ group: "g-lab", sort: "name" })), view({ sort: "name" }));
});

test("sorting: numbers count as numbers, equal ones go by name, the unknown goes last", () => {
  assert.deepEqual(shown({ sort: "name" }), ["Old", "Phone 2", "Phone 2 (virtual 1)", "Phone 10", "Pixel", "Work iPhone"]);
  assert.deepEqual(shown({ sort: "status" }), ["Phone 2", "Phone 2 (virtual 1)", "Phone 10", "Work iPhone", "Old", "Pixel"]);
  assert.deepEqual(shown({ sort: "battery" }), ["Old", "Phone 2", "Phone 2 (virtual 1)", "Work iPhone", "Phone 10", "Pixel"]);
  assert.equal(FLEET[0].name, "Phone 10", "the list that came in is not reordered");
});

test("headings: computers only when there are several, each phone once", () => {
  const at = (groupBy: PhoneView["groupBy"], list = FLEET) => phoneSections(list, groupBy).map((s) => [s.label, names(s.phones).length]);
  assert.deepEqual(at("auto"), [["desk", 5], ["garage", 1]]);
  assert.deepEqual(at("auto", FLEET.slice(0, 2)), [["", 2]]);
  assert.deepEqual(at("host", FLEET.slice(0, 2)), [["desk", 2]]);
  assert.deepEqual(at("none"), [["", 6]]);
  assert.deepEqual(at("status"), [["Online", 3], ["Unauthorized", 1], ["Unreachable", 1], ["Offline", 1]]);
  assert.deepEqual(at("group"), [["Farm", 1], ["Lab", 1], ["No group", 4]]);
  assert.deepEqual(at("platform"), [["Android", 5], ["iPhone", 1]]);
  assert.deepEqual(phoneSections([], "auto"), []);
  assert.deepEqual(names(tileOrder(FLEET, "group")).slice(0, 2), ["Phone 10", "Phone 2"]);
});

test("choices are what the phones have", () => {
  const choices = viewChoices(FLEET, { Pixel: ["arena", "Nightly"] });
  assert.deepEqual(choices.tags.map((t) => t.name), ["Arena", "Nightly"], "one entry per tag, whatever its letter case");
  assert.deepEqual(choices.statuses.map((s) => s.id), ["online", "unauthorized", "stale", "offline"]);
  assert.deepEqual(choices.hosts.map((h) => h.name), ["desk", "garage"]);
  assert.deepEqual(choices.groups.map((g) => g.name), ["Farm", "Lab"]);
});

test("a filter for something that is gone does not hide every phone", () => {
  const choices = viewChoices(FLEET.slice(1, 2));
  const usable = usableView(view({ group: "g-farm", tag: "arena", host: "h2", platform: "ios", kind: "display", sort: "name" }), choices);
  assert.deepEqual(usable, view({ sort: "name" }));
  assert.equal(usableView(view({ group: "none" }), choices).group, "none");
  assert.equal(usableView(view({ status: "offline" }), choices).status, "offline", "a phone can go offline in a moment");
});

test("saving keeps only what was changed and survives damage", () => {
  assert.equal(serializeView(DEFAULT_VIEW), null);
  const chosen = view({ status: "online", groupBy: "status", tag: "arena" });
  assert.deepEqual(parseView(serializeView(chosen)), chosen);
  for (const raw of [null, "", "null", "5", "{", '{"sort":"size","status":"asleep","group":7}']) assert.deepEqual(parseView(raw), DEFAULT_VIEW, String(raw));
});

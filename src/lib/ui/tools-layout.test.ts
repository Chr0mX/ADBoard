import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { TASKBAR_TOOL_GROUP, TASKBAR_TOOL_IDS, type TaskbarGroup } from "./taskbar-pins.ts";
import {
  PANEL_SWITCH_TOOL,
  TOOL_CAPTIONS,
  TOOL_GROUP_ORDER,
  fitBand,
  panelKeys,
  clampTop,
  parsePlaces,
  parseToolsLayout,
  placeFor,
  shareFromTop,
  toolsOpenByDefault,
  topFromShare,
  withPlace,
} from "./tools-layout.ts";

describe("tool groups", () => {
  const listed = Object.values(TOOL_GROUP_ORDER).flat();

  it("hold every pinnable tool exactly once", () => {
    assert.deepEqual([...listed].sort(), [...TASKBAR_TOOL_IDS].sort());
  });

  it("match the groups the bottom bar uses", () => {
    for (const [group, ids] of Object.entries(TOOL_GROUP_ORDER)) {
      for (const id of ids) assert.equal(TASKBAR_TOOL_GROUP[id], group as TaskbarGroup, id);
    }
  });

  it("give every tool a caption short enough for a key", () => {
    for (const id of TASKBAR_TOOL_IDS) {
      assert.ok(TOOL_CAPTIONS[id].length > 0 && TOOL_CAPTIONS[id].length <= 7, `${id}: ${TOOL_CAPTIONS[id]}`);
    }
  });

  it("leave only the switch tool off the bottom panel's keys", () => {
    assert.equal(panelKeys().length, TASKBAR_TOOL_IDS.length - 1);
    assert.ok(!panelKeys().includes(PANEL_SWITCH_TOOL));
  });
});

describe("layout choice", () => {
  it("defaults to the bottom panel and keeps a stored rail", () => {
    assert.equal(parseToolsLayout(null), "console");
    assert.equal(parseToolsLayout("nonsense"), "console");
    assert.equal(parseToolsLayout("rail"), "rail");
    assert.equal(parseToolsLayout("console"), "console");
  });

  it("opens only the rail by itself, and only on a tall screen", () => {
    assert.equal(toolsOpenByDefault("rail", 844), true);
    assert.equal(toolsOpenByDefault("rail", 390), false);
    assert.equal(toolsOpenByDefault("console", 844), false);
  });
});

describe("fitBand", () => {
  const base = { height: 300, top: 8, bottom: 700 };

  it("keeps the preferred place when it fits", () => {
    assert.deepEqual(fitBand({ ...base, preferredTop: 96 }), { top: 96, maxHeight: null });
  });

  it("moves up from the bottom edge", () => {
    assert.deepEqual(fitBand({ ...base, preferredTop: 600 }), { top: 400, maxHeight: null });
  });

  it("goes below a blocked bar", () => {
    assert.deepEqual(fitBand({ ...base, preferredTop: 40, blocked: [[0, 120]] }), { top: 120, maxHeight: null });
  });

  it("takes the free band nearest the preferred place", () => {
    const placed = fitBand({ preferredTop: 330, height: 100, top: 0, bottom: 700, blocked: [[300, 420]] });
    assert.deepEqual(placed, { top: 420, maxHeight: null });
  });

  it("shortens into the tallest band when nothing is tall enough", () => {
    assert.deepEqual(fitBand({ preferredTop: 96, height: 380, top: 44, bottom: 260 }), { top: 44, maxHeight: 216 });
  });

  it("still shows something when every band is tiny", () => {
    assert.deepEqual(fitBand({ preferredTop: 0, height: 380, top: 0, bottom: 200, blocked: [[50, 150]] }), {
      top: 0,
      maxHeight: 200,
    });
  });
});

describe("a moved rail or side key", () => {
  const room = { top: 50, bottom: 750 };

  it("is never outside the room, whatever was dragged or saved", () => {
    for (const height of [76, 400, 700, 900]) {
      for (const wanted of [-5000, 0, 50, 333, 700, 5000]) {
        const top = clampTop(wanted, room, height);
        assert.ok(top >= room.top, `${height} at ${wanted}`);
        if (height <= 700) assert.ok(top + height <= room.bottom, `${height} at ${wanted}`);
      }
      for (const share of [0, 0.4, 1]) assert.ok(topFromShare(share, room, height) >= room.top);
    }
  });

  it("comes back to the same spot, and to the same share of a smaller room", () => {
    const share = shareFromTop(400, room, 100);
    assert.equal(topFromShare(share, room, 100), 400);
    const small = { top: 50, bottom: 350 };
    const there = topFromShare(share, small, 100);
    assert.ok(there > 150 && there + 100 <= 350, String(there));
    assert.equal(shareFromTop(400, room, 900), 0, "no room to move in");
  });

  it("is remembered for each screen width and part", () => {
    let raw: string | null = null;
    raw = withPlace(parsePlaces(raw), "rail", 390, 0.25);
    raw = withPlace(parsePlaces(raw), "rail", 844, 1.7);
    raw = withPlace(parsePlaces(raw), "key", 390, 0.6);
    const places = parsePlaces(raw);
    assert.equal(placeFor(places, "rail", 390), 0.25);
    assert.equal(placeFor(places, "rail", 390.4), 0.25);
    assert.equal(placeFor(places, "rail", 844), 1);
    assert.equal(placeFor(places, "key", 390), 0.6);
    assert.equal(placeFor(places, "key", 844), null);
  });

  it("keeps the newest widths only", () => {
    let raw: string | null = null;
    for (let width = 300; width < 320; width += 1) raw = withPlace(parsePlaces(raw), "rail", width, 0.5);
    const places = parsePlaces(raw);
    assert.equal(Object.keys(places.rail).length, 8);
    assert.equal(placeFor(places, "rail", 319), 0.5);
    assert.equal(placeFor(places, "rail", 300), null);
  });

  it("ignores damaged entries", () => {
    for (const raw of [null, "", "{", "null", "7", '{"rail":null}', '{"rail":{"w390":"x","390":0.5,"wide":1}}', '{"rail":{"w390":null}}']) {
      assert.deepEqual(parsePlaces(raw), { rail: {}, key: {} }, String(raw));
    }
    assert.equal(placeFor(parsePlaces('{"rail":{"w390":-3}}'), "rail", 390), 0);
  });
});

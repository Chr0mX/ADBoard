import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { TASKBAR_TOOL_GROUP, TASKBAR_TOOL_IDS, type TaskbarGroup } from "./taskbar-pins.ts";
import {
  PANEL_SWITCH_TOOL,
  TOOL_CAPTIONS,
  TOOL_GROUP_ORDER,
  fitBand,
  panelKeys,
  parseToolsLayout,
  toolsOpenByDefault,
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

import assert from "node:assert/strict";
import test from "node:test";
import { RESUME_QUEUE } from "./backpressure.ts";
import { CATCH_UP_MS, NO_KEYFRAME_MS, NO_PICTURE_MS, catchingUp, hevcFails, hevcUnit } from "./hevc.ts";

const header = (type: number) => type << 1;

test("a picture is told from parameter sets, and a keyframe from the others", () => {
  assert.deepEqual(hevcUnit([32, 33, 34, 19].map(header)), { key: true, picture: true });
  assert.deepEqual(hevcUnit([32, 33, 34].map(header)), { key: false, picture: false });
  assert.deepEqual(hevcUnit([header(1)]), { key: false, picture: true });
  for (const irap of [16, 17, 18, 19, 20, 21]) assert.equal(hevcUnit([header(irap)]).key, true, String(irap));
  assert.equal(hevcUnit([header(9)]).key, false);
  assert.equal(hevcUnit([header(39), header(1)]).key, false, "extra information is no slice");
  assert.deepEqual(hevcUnit([]), { key: false, picture: false });
  // The forbidden bit and the layer's high bit do not change the type.
  assert.equal(hevcUnit([header(19) | 1]).key, true);
});

test("the queue after catching up is no backlog, until it is empty or took too long", () => {
  const at = (left: number, queue: number, sinceMs = 100) => catchingUp({ left, queue, drained: RESUME_QUEUE, sinceMs });
  assert.equal(at(5, 0), true, "more of them are on the way");
  assert.equal(at(0, 80), true, "all here, not all decoded: a new picture waits behind them");
  assert.equal(at(0, RESUME_QUEUE - 1), false);
  assert.equal(at(0, 80, CATCH_UP_MS), false, "a decoder this slow is behind for good");
});

test("HEVC is given up when pictures come and none shows, or when none can be started from", () => {
  const at = (more: Partial<Parameters<typeof hevcFails>[0]>) => hevcFails({ now: 100_000, firstUnitAt: null, heldBackSince: null, decoded: 0, ...more });
  assert.equal(at({}), false, "a still screen sends nothing: that is no failure");
  assert.equal(at({ firstUnitAt: 100_000 - NO_PICTURE_MS + 1 }), false);
  assert.equal(at({ firstUnitAt: 100_000 - NO_PICTURE_MS }), true);
  assert.equal(at({ firstUnitAt: 0, decoded: 1 }), false, "it has shown a picture");
  assert.equal(at({ heldBackSince: 100_000 - NO_KEYFRAME_MS + 1 }), false);
  assert.equal(at({ heldBackSince: 100_000 - NO_KEYFRAME_MS }), true);
});

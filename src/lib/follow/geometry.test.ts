import { test } from "node:test";
import assert from "node:assert/strict";
import { screenCut, strokeOf, touchCuts } from "./geometry.ts";

test("a touch is framed by a square around the finger, a wider one, and the screen", () => {
  const cuts = touchCuts({ x: 0.5, y: 0.5 }, 400, 800);
  assert.equal(cuts.length, 3);
  const [near, wide, screen] = cuts;
  // Square in pixels: 18 % of the short side.
  assert.ok(Math.abs(near.crop.width * 400 - 72) < 1e-9 && Math.abs(near.crop.height * 800 - 72) < 1e-9);
  assert.ok(wide.crop.width > near.crop.width);
  assert.ok(Math.abs(near.anchor!.x - 0.5) < 1e-9 && Math.abs(near.anchor!.y - 0.5) < 1e-9);
  assert.ok(near.roi.x < near.crop.x && near.roi.width > near.crop.width);
  assert.deepEqual(screen, screenCut());
});

test("at an edge the square stays on the screen and remembers where the finger was", () => {
  const [near] = touchCuts({ x: 0.01, y: 1 }, 400, 800);
  assert.equal(near.crop.x, 0);
  assert.ok(Math.abs(near.crop.y + near.crop.height - 1) < 1e-9);
  assert.ok(near.anchor!.x < 0.1);
  assert.ok(Math.abs(near.anchor!.y - 1) < 1e-9);
  assert.equal(near.roi.x, 0);
  assert.ok(near.roi.y + near.roi.height <= 1 + 1e-9);
});

test("no picture, no cuts", () => {
  assert.deepEqual(touchCuts({ x: 0.5, y: 0.5 }, 0, 800), []);
});

test("a tap is one point with a short hold", () => {
  const point = { x: 0.3, y: 0.4 };
  assert.deepEqual(strokeOf([{ at: 1000, point }, { at: 1004, point }]), { pointer: 0, startMs: 0, durationMs: 30, points: [point] });
  assert.equal(strokeOf([]), null);
});

test("a long drag is thinned and still ends where it ended", () => {
  const samples = Array.from({ length: 1000 }, (_, i) => ({ at: i, point: { x: i / 999, y: 0.5 } }));
  const stroke = strokeOf(samples)!;
  assert.ok(stroke.points.length <= 121, String(stroke.points.length));
  assert.deepEqual(stroke.points.at(-1), { x: 1, y: 0.5 });
  assert.equal(stroke.durationMs, 999);
});

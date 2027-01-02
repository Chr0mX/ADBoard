import "../testing/tsx-loader.mjs";
import assert from "node:assert/strict";
import { test } from "node:test";

const { SIDE_MAX_W, SIDE_MIN_W, TILE_FRAME_H, TILE_FRAME_W, sideLayout } = await import("./side-screens");

const PHONE = 900 / 1600;

test("four other phones stand two on each side, small, and all fit", () => {
  const got = sideLayout(4, 400, 620, PHONE)!;
  assert.deepEqual([got.left, got.right, got.more], [2, 2, 0]);
  assert.ok(got.tileW >= SIDE_MIN_W && got.tileW <= SIDE_MAX_W);
  const rows = Math.ceil(got.left / got.cols);
  assert.ok(got.cols * got.tileW + (got.cols - 1) * 8 <= 400);
  assert.ok(rows * ((got.tileW - TILE_FRAME_W) / PHONE + TILE_FRAME_H) + (rows - 1) * 8 <= 620);
});

test("an odd one goes left, and one phone is on the left alone", () => {
  assert.deepEqual([sideLayout(3, 400, 620, PHONE)!.left, sideLayout(3, 400, 620, PHONE)!.right], [2, 1]);
  assert.deepEqual([sideLayout(1, 400, 620, PHONE)!.left, sideLayout(1, 400, 620, PHONE)!.right], [1, 0]);
});

test("more phones than there is room for: as many as can be seen, and the rest is counted", () => {
  const got = sideLayout(60, 200, 400, PHONE)!;
  assert.ok(got.more > 0 && got.left + got.right + got.more === 60);
  assert.ok(got.tileW >= SIDE_MIN_W);
});

test("no other phone, or no room: nothing", () => {
  for (const [n, w, h] of [[0, 400, 600], [3, 60, 600], [3, 400, 80], [3, 0, 0], [3, -20, 600]]) assert.equal(sideLayout(n, w, h, PHONE), null, `${n} ${w} ${h}`);
});

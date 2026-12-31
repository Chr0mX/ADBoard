import "../testing/tsx-loader.mjs";
import assert from "node:assert/strict";
import { test } from "node:test";

const { CUSTOM_LIMITS, STREAM_PRESETS, checkDraft, compareWithPhones, draftOf, presetText, sameValues } = await import("./stream-settings");

const phone = (name: string, width: number, height: number) => ({ name, resolution: { width, height } });
const good = { size: "1280", mbps: "4", fps: "30" };

test("every preset says its long edge, bitrate and FPS, and 0 is the phone's own size", () => {
  assert.deepEqual(STREAM_PRESETS.map(presetText), [
    "max 720 px, 1 Mbps, 15 FPS",
    "max 1280 px, 8 Mbps (scrcpy's default), no FPS limit",
    "max 1920 px, 8 Mbps, 60 FPS",
    "phone's current size, 16 Mbps, 60 FPS",
  ]);
});

test("Custom takes its limits, and says what is wrong outside them", () => {
  assert.deepEqual(checkDraft(good), { values: { maxSize: 1280, videoBitRate: 4_000_000, maxFps: 30 }, errors: {} });
  for (const size of ["0", "120", "4096"]) assert.ok(checkDraft({ ...good, size }).values, size);
  for (const size of ["", "-1", "1", "119", "4097", "12.5", "x"]) assert.match(checkDraft({ ...good, size }).errors.size ?? "", /Use 0, or a whole number from 120 to 4096/, size);
  for (const mbps of ["0.25", "40"]) assert.ok(checkDraft({ ...good, mbps }).values, mbps);
  for (const mbps of ["", "0.2", "41"]) assert.match(checkDraft({ ...good, mbps }).errors.mbps ?? "", /0\.25 to 40 Mbps/, mbps);
  for (const fps of ["5", "120"]) assert.ok(checkDraft({ ...good, fps }).values, fps);
  for (const fps of ["", "4", "121", "29.5"]) assert.match(checkDraft({ ...good, fps }).errors.fps ?? "", /5 to 120/, fps);
  assert.equal(CUSTOM_LIMITS.maxSize.min, 0);
});

test("what was saved comes back into the fields unchanged", () => {
  const values = { maxSize: 0, videoBitRate: 250_000, maxFps: 5 };
  assert.ok(sameValues(checkDraft(draftOf(values)).values!, values));
  assert.ok(!sameValues(values, { ...values, maxFps: 6 }));
});

test("the hint compares the stream with the phone's display size", () => {
  const tall = phone("S24", 1080, 2400);
  const small = phone("Note8", 900, 1600);
  assert.deepEqual(compareWithPhones(1280, [tall]), ["Stream is downscaled for smoother viewing. Apps still run at the phone's full resolution."]);
  assert.deepEqual(compareWithPhones(2560, [small]), ["Higher than the phone's current display size: won't add extra detail."]);
  assert.deepEqual(compareWithPhones(0, [small]), ["The stream matches the phone's current display size: 900 × 1600."]);
  assert.deepEqual(compareWithPhones(1600, [small]), [], "exactly the phone's size needs no remark");
  // Two phones on either side of the limit: each line names its own.
  const both = compareWithPhones(1920, [tall, small]);
  assert.match(both[0], /downscaled for smoother viewing \(S24\)/);
  assert.match(both[1], /display size \(Note8\)/);
  assert.deepEqual(compareWithPhones(1280, [phone("New", 0, 0)]), [], "nothing is claimed about a phone whose size is unknown");
});

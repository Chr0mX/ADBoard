import assert from "node:assert/strict";
import { test } from "node:test";
import { createSegmentQueue, quotaRange, strandedSeekTarget, trimRange } from "./mse-queue-core.ts";

test("the queue never grows past its limit and resumes on a keyframe", () => {
  const queue = createSegmentQueue<number>(3);
  assert.equal(queue.push(1, true), true);
  assert.equal(queue.push(2, false), true);
  assert.equal(queue.push(3, false), true);
  // Full: everything waiting is thrown away with the new segment.
  assert.equal(queue.push(4, false), false);
  assert.equal(queue.length, 0);
  assert.equal(queue.dropped, 4);
  // Delta frames after the gap cannot be decoded: refused until a keyframe.
  assert.equal(queue.push(5, false), false);
  assert.equal(queue.push(6, true), true);
  assert.equal(queue.push(7, false), true);
  assert.equal(queue.length, 2);
  for (let i = 0; i < 1000; i += 1) queue.push(i, i % 30 === 0);
  assert.ok(queue.length <= 3);
});

test("the init segment is never refused, and FIFO order holds", () => {
  const queue = createSegmentQueue<string>(1);
  queue.push("a", true);
  queue.pushRequired("init");
  assert.equal(queue.shift(), "a");
  queue.unshift("a");
  assert.equal(queue.shift(), "a");
  assert.equal(queue.shift(), "init");
  assert.equal(queue.shift(), undefined);
});

test("trim cuts only at a keyframe, never inside a GOP", () => {
  const keys = [0, 9.9, 19.8];
  assert.equal(trimRange(0, 10, 10.2, keys), null, "no keyframe far enough behind the playhead: keep everything");
  assert.equal(trimRange(0, 13.5, 14, keys), null, "9.9 is only 3.6 s behind: too close");
  assert.deepEqual(trimRange(0, 15, 16, keys), { start: 0, end: 9.9 - 0.002 });
  assert.deepEqual(trimRange(9.9, 26, 27, keys), { start: 9.9, end: 19.8 - 0.002 });
  assert.equal(trimRange(0, 15, 16, []), null, "no keyframe times known");
  assert.equal(trimRange(9.9, 15, 16, [9.9]), null, "the keyframe at the start is not a cut point");
  assert.equal(trimRange(5, 9, 9.5, [6, 7]), null, "less than 2 s to free");
});

test("trim never removes the newest video, even when the playhead is stranded past it", () => {
  assert.equal(trimRange(90, 116, 93, [90, 92]), null, "a playhead 23 s ahead of the data must not empty the buffer");
  assert.deepEqual(trimRange(80, 116, 93, [80, 85, 92]), { start: 80, end: 85 - 0.002 }, "limit is 4 s behind the newest data");
});

test("a full buffer frees space up to the first keyframe behind the playhead", () => {
  assert.deepEqual(quotaRange(0, 15, [0, 9.9, 19.8]), { start: 0, end: 9.9 - 0.002 });
  assert.equal(quotaRange(0, 5, [0, 9.9]), null, "the only keyframe is ahead of the playhead");
  assert.equal(quotaRange(0, 15, []), null);
});
test("a playhead past all buffered video (a tab that was hidden) is sent back to just behind the newest picture", () => {
  assert.equal(strandedSeekTarget(90, 93, 116), 92.9);
  assert.equal(strandedSeekTarget(90, 93, 93.4), null, "a few frames of starvation is normal");
  assert.equal(strandedSeekTarget(90, 93, 91), null, "inside the buffer");
  assert.equal(strandedSeekTarget(90, 93, 80), 92.9, "before the buffer (trimmed under the playhead)");
  assert.equal(strandedSeekTarget(0, 0, 5), null, "nothing buffered");
});

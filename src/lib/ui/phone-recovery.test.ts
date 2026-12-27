import assert from "node:assert/strict";
import test from "node:test";
import { RECOVERY, recoveryCopy } from "./phone-recovery.ts";

const s24 = { name: "S24" };
const s9 = { name: "S9" };

test("one phone is named in the question", () => {
  const copy = recoveryCopy({ reconnect: [s24] });
  assert.equal(copy.title, "Reconnect video on S24?");
  assert.deepEqual(copy.lines, [RECOVERY.reconnect.effect]);
  assert.equal(copy.confirmLabel, "Reconnect video");
});

test("several phones are counted in the question and named below it", () => {
  const copy = recoveryCopy({ restartAdb: [s24, s9] });
  assert.equal(copy.title, "Restart ADB on 2 phones?");
  assert.equal(copy.lines[0], "S24, S9");
  assert.match(copy.lines[1], /interrupted/);
});

test("the toolbar says which phones get which", () => {
  const copy = recoveryCopy({ reconnect: [s24], restartAdb: [s9] });
  assert.equal(copy.title, "Reconnect 2 phones?");
  assert.match(copy.lines[0], /^Reconnect video: S24\./);
  assert.match(copy.lines[1], /offline: S9\.$/);
});

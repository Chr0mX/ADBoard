import assert from "node:assert/strict";
import test from "node:test";
import { formatBytes, formatDuration, legFraction, transferLine, transferSummary, type Transfer } from "./transfer-core.ts";

const base: Transfer = { id: 1, label: "a.zip", state: "running", dir: "to-phone", startedAt: 0 };

test("legs of an operation share the progress bar", () => {
  assert.equal(legFraction(0, 2, 50, 100), 0.25);
  assert.equal(legFraction(1, 2, 0, 100), 0.5);
  assert.equal(legFraction(1, 2, 100, 100), 1);
  assert.equal(legFraction(0, 1, 5, 0), 0, "an unknown total reports nothing");
  assert.equal(legFraction(0, 2, 500, 100), 0.5, "over-reporting is capped inside its leg");
});

test("sizes and times read naturally", () => {
  assert.equal(formatBytes(512), "512 B");
  assert.equal(formatBytes(1536), "1.5 KB");
  assert.equal(formatBytes(3 * 1024 * 1024), "3.0 MB");
  assert.equal(formatBytes(250 * 1024 * 1024), "250 MB");
  assert.equal(formatDuration(18), "18 s");
  assert.equal(formatDuration(125), "2 min 05 s");
  assert.equal(formatDuration(3700), "1 h 01 min");
});

test("a running line shows percent, speed and time left once they mean something", () => {
  assert.equal(transferLine(base, 500), "Starting…");
  assert.equal(transferLine({ ...base, fraction: 0.42 }, 500), "42%");
  const line = transferLine({ ...base, fraction: 0.5, sizeBytes: 100 * 1024 * 1024, legs: 2 }, 10_000);
  assert.equal(line, "50% · 10.0 MB/s · 10 s left");
  assert.equal(transferLine({ ...base, fraction: 0.999 }, 10_000), "99%", "never says 100% before it is done");
});

test("finished transfers say how they ended", () => {
  assert.equal(transferLine({ ...base, state: "done" }, 0), "Done");
  assert.equal(transferLine({ ...base, state: "error" }, 0), "Failed");
  assert.equal(transferLine({ ...base, state: "cancelled" }, 0), "Cancelled");
});

test("the screen-reader summary counts each state", () => {
  const list: Transfer[] = [base, { ...base, id: 2, state: "done" }, { ...base, id: 3, state: "error" }, { ...base, id: 4, state: "error" }];
  assert.equal(transferSummary(list), "Transfers: 1 running, 1 done, 2 failed.");
  assert.equal(transferSummary([]), "");
});

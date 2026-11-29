import assert from "node:assert/strict";
import { test } from "node:test";
import { checklist, summary, type IosPhone } from "./ios-devices.ts";

const states = (step: IosPhone["step"], blocked = false) => checklist({ step, blocked }).map((r) => r.state);

test("a phone that is ready has every row done", () => {
  assert.deepEqual(states("ready"), ["done", "done", "done", "done", "done", "done"]);
});

test("an untrusted phone is stuck on the trust row", () => {
  assert.deepEqual(states("trust", true), ["done", "problem", "pending", "pending", "pending", "pending"]);
});

test("a missing WebDriverAgent leaves earlier rows done and later ones pending", () => {
  assert.deepEqual(states("findingWda", true), ["done", "done", "done", "done", "problem", "pending"]);
});

test("a step that is only working shows as current, not as a problem", () => {
  assert.deepEqual(states("mounting"), ["done", "done", "done", "current", "pending", "pending"]);
  assert.deepEqual(states("waiting"), ["done", "done", "done", "done", "done", "current"]);
});

test("a failure with no known cause sticks on the last row", () => {
  assert.deepEqual(states("failed"), ["done", "done", "done", "done", "done", "problem"]);
});

test("the summary says ready, starting or needs attention", () => {
  assert.equal(summary({ step: "ready", blocked: false, message: "" }), "Ready");
  assert.equal(summary({ step: "launching", blocked: false, message: "" }), "Starting");
  assert.equal(summary({ step: "trust", blocked: true, message: "" }), "Needs attention");
});

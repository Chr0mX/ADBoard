import assert from "node:assert/strict";
import test from "node:test";
import { nextTrapTarget } from "./use-focus-trap.ts";

const items = ["a", "b", "c"];

test("Tab inside the dialog moves on, and wraps from the last to the first", () => {
  assert.equal(nextTrapTarget(items, "a", false, true), null, "the browser moves focus a to b");
  assert.equal(nextTrapTarget(items, "c", false, true), "a");
});

test("Shift+Tab wraps from the first to the last", () => {
  assert.equal(nextTrapTarget(items, "a", true, true), "c");
  assert.equal(nextTrapTarget(items, "b", true, true), null);
});

test("focus outside the dialog is pulled back in", () => {
  assert.equal(nextTrapTarget(items, null, false, false), "a");
  assert.equal(nextTrapTarget(items, "x", true, false), "c");
});

test("a dialog with nothing to focus leaves Tab alone", () => {
  assert.equal(nextTrapTarget([], null, false, false), null);
});

import assert from "node:assert/strict";
import test from "node:test";
import { indexByLetter, nextIndex } from "./roving.ts";

test("arrows move and wrap, in both directions", () => {
  assert.equal(nextIndex("ArrowDown", 0, 3), 1);
  assert.equal(nextIndex("ArrowRight", 2, 3), 0);
  assert.equal(nextIndex("ArrowUp", 0, 3), 2);
  assert.equal(nextIndex("ArrowLeft", 2, 3), 1);
});

test("with nothing focused yet, down starts at the first and up at the last", () => {
  assert.equal(nextIndex("ArrowDown", -1, 4), 0);
  assert.equal(nextIndex("ArrowUp", -1, 4), 3);
});

test("Home and End jump; other keys are left to the page", () => {
  assert.equal(nextIndex("Home", 2, 4), 0);
  assert.equal(nextIndex("End", 0, 4), 3);
  assert.equal(nextIndex("Enter", 0, 4), null);
  assert.equal(nextIndex("ArrowDown", 0, 0), null);
});

test("a letter goes to the next item that starts with it", () => {
  const items = ["Reconnect video", "Restart ADB", "Reboot", "Shutdown"];
  assert.equal(indexByLetter("r", items, 0), 1);
  assert.equal(indexByLetter("R", items, 2), 0, "wraps round");
  assert.equal(indexByLetter("s", items, -1), 3);
  assert.equal(indexByLetter("x", items, 0), null);
  assert.equal(indexByLetter(" ", items, 0), null, "Space presses the item");
  assert.equal(indexByLetter("Tab", items, 0), null);
});

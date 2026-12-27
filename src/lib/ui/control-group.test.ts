import assert from "node:assert/strict";
import test from "node:test";
import { controlGroupLabel } from "./control-group.ts";

const phones = (...names: string[]) => names.map((name) => ({ id: name.toLowerCase(), name }));

test("nothing is shown while only the shown phone is controlled", () => {
  assert.equal(controlGroupLabel("selected", phones("A", "B"), "a"), null);
  assert.equal(controlGroupLabel(undefined, phones("A", "B"), "a"), null);
  assert.equal(controlGroupLabel("all", phones("A"), "a"), null, "a group of one is just that phone");
  assert.equal(controlGroupLabel("multi", phones("A"), "a"), null);
  assert.equal(controlGroupLabel("all", [], "a"), null, "the stage already says the phone is offline");
});

test("a group says how many phones and which group", () => {
  const twelve = Array.from({ length: 12 }, (_, i) => ({ id: `p${i}`, name: `P${i}` }));
  assert.equal(controlGroupLabel("all", twelve, "p3"), "Controlling 12 phones (all online phones)");
  assert.equal(controlGroupLabel("multi", phones("A", "B", "C"), "b"), "Controlling 3 phones (the ticked phones)");
});

test("input that skips the phone on screen is said so", () => {
  assert.equal(controlGroupLabel("multi", phones("B"), "a"), "Controlling B, not the phone shown");
  assert.equal(controlGroupLabel("multi", phones("B", "C"), "a"), "Controlling 2 phones (the ticked phones, not the one shown)");
  assert.equal(controlGroupLabel("multi", [], "a"), "No ticked phone to control");
});

import assert from "node:assert/strict";
import test from "node:test";
import { compareTargets, shortNames, startingTargets } from "./control-targets.ts";

const phone = (id: string, status = "online") => ({ id, name: id.toUpperCase(), status });
const fleet = [phone("a"), phone("b"), phone("c"), phone("off", "offline")];

test("the same online phones are the same choice", () => {
  assert.deepEqual(compareTargets(fleet, new Set(["a", "b"]), [fleet[0], fleet[1]]), { state: "same" });
  assert.deepEqual(compareTargets(fleet, new Set(["a", "off"]), [fleet[0]]), { state: "same" }, "an offline tick is not a difference");
});

test("a phone more or less is a difference, and Control's phones are named", () => {
  assert.deepEqual(compareTargets(fleet, new Set(["a", "b"]), [fleet[0]]), { state: "differs", control: "A" });
  assert.deepEqual(compareTargets(fleet, new Set(["a"]), [fleet[0], fleet[1]]), { state: "differs", control: "A, B" });
  assert.deepEqual(compareTargets(fleet, new Set(), [fleet[2]]), { state: "differs", control: "C" });
});

test("nothing is said when Control drives none of the page's phones", () => {
  assert.deepEqual(compareTargets(fleet, new Set(["a"]), []), { state: "none" });
  assert.deepEqual(compareTargets(fleet, new Set(["a"]), [phone("iphone")]), { state: "none" });
});

test("many names are shortened", () => {
  assert.equal(shortNames(fleet.slice(0, 3)), "A, B, C");
  assert.equal(shortNames([...fleet, phone("d")]), "A, B, C and 2 more");
});

test("a page opened from one phone's menu starts with that phone only, whatever Control drives", () => {
  assert.deepEqual(startingTargets(fleet, "c", [fleet[0], fleet[1]]), ["c"]);
  assert.deepEqual(startingTargets(fleet, null, [fleet[0], fleet[1]]), ["a", "b"]);
  assert.deepEqual(startingTargets(fleet, "gone", [fleet[1]]), ["b"]);
  assert.deepEqual(startingTargets(fleet, null, []), ["a"], "with no target the first phone is ticked");
  assert.deepEqual(startingTargets(fleet, null, [phone("iphone")], [fleet[2]]), ["c"], "a phone this page does not list is no target");
  assert.deepEqual(startingTargets(fleet, null, [], []), []);
});

import assert from "node:assert/strict";
import test from "node:test";
import { BROWSER_KEYS, BUILDER_KEYS, CONTROL_MODE_KEY, USER_KEYS } from "./prefs-keys.ts";

const SAVED: readonly string[] = [...USER_KEYS, ...BROWSER_KEYS, ...BUILDER_KEYS];

test("the control mode never leaves the browser it was chosen in", () => {
  // BROWSER_KEYS counts too: a browser seen for the first time copies the newest other browser's entry.
  assert.equal(SAVED.includes(CONTROL_MODE_KEY), false);
  assert.equal(SAVED.includes("adboard-control-mode"), false, "the key that used to be synced");
  assert.notEqual(CONTROL_MODE_KEY, "adboard-control-mode", "a mode synced by an older version is not picked up again");
});

test("a key is saved in one place only", () => {
  assert.equal(new Set(SAVED).size, SAVED.length);
});

test("the phone app's layout is never a shared setting", () => {
  assert.deepEqual(USER_KEYS.filter((key) => key.startsWith("adboard-m-")), []);
});

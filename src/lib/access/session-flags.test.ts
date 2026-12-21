import assert from "node:assert/strict";
import test from "node:test";
import { isGlobalAdminSession, setGlobalAdminSession, sharedStoreReadable, sharedStoreWritable } from "./session-flags.ts";

test("a Global Admin (and an install with no accounts) syncs every shared store both ways", () => {
  setGlobalAdminSession(true);
  assert.equal(isGlobalAdminSession(), true);
  for (const name of ["macros", "desk", "user-config", "browser-state"]) assert.equal(sharedStoreReadable(name), true, name);
  assert.equal(sharedStoreWritable(), true);
});

test("anyone else reads only the macro library and never writes a shared store", () => {
  setGlobalAdminSession(false);
  assert.equal(sharedStoreReadable("macros"), true);
  for (const name of ["desk", "user-config", "browser-state", "builder-state", "macro-queue"]) assert.equal(sharedStoreReadable(name), false, name);
  assert.equal(sharedStoreWritable(), false);
  setGlobalAdminSession(true);
});

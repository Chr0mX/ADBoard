import assert from "node:assert/strict";
import { test } from "node:test";
import { installStep, isSignatureMismatch } from "./shizuku-install.ts";

test("only the agent's marker asks for an uninstall", () => {
  assert.equal(isSignatureMismatch("SIGNATURE_MISMATCH: different key"), true);
  assert.equal(isSignatureMismatch("Failure [INSTALL_FAILED_OLDER_SDK]"), false);
  assert.equal(isSignatureMismatch(undefined), false);
});

test("the cached copy says when GitHub was not asked", () => {
  assert.match(installStep("cached", "v1", "Could not check GitHub."), /Cached v1\. Could not check GitHub\./);
});

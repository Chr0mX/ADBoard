import assert from "node:assert/strict";
import test from "node:test";
import { loginUrl, safeNext } from "./next-url.ts";

test("only same-site paths are accepted as the return address", () => {
  assert.equal(safeNext("/"), "/");
  assert.equal(safeNext("/m/more/files/?a=1#x"), "/m/more/files/?a=1#x");
  for (const bad of [null, undefined, "", "files", "//evil.test", "/\\evil.test", "https://evil.test/", "javascript:alert(1)", "/a\nb", "/login/", "/login", "/api/devices", "/ws"]) {
    assert.equal(safeNext(bad as string | null), null, String(bad));
  }
  assert.equal(safeNext("/" + "a".repeat(1100)), null);
});

test("the login address carries where the visitor was", () => {
  assert.equal(loginUrl("/m/more/files/?x=1"), "/login/?next=%2Fm%2Fmore%2Ffiles%2F%3Fx%3D1");
  assert.equal(loginUrl("/login/"), "/login/");
  assert.equal(loginUrl("//evil.test"), "/login/");
});

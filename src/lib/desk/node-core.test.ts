import assert from "node:assert/strict";
import { test } from "node:test";
import { EMPTY_FORM, formInput, formatUptime, probeText } from "./node-core.ts";

test("uptime reads in the two largest units", () => {
  assert.equal(formatUptime(5), "5 s");
  assert.equal(formatUptime(125), "2 min");
  assert.equal(formatUptime(3_700), "1 h 1 min");
  assert.equal(formatUptime(90_000), "1 d 1 h");
  assert.equal(formatUptime(-1), "—");
});

test("an empty token field keeps the saved token; ticking remove clears it", () => {
  assert.equal("token" in formInput({ ...EMPTY_FORM, name: "a" }), false);
  assert.equal(formInput({ ...EMPTY_FORM, token: " abc " }).token, "abc");
  assert.equal(formInput({ ...EMPTY_FORM, token: "abc", clearToken: true }).token, "");
  assert.deepEqual(formInput({ ...EMPTY_FORM, tags: "a, ,b" }).tags, ["a", "b"]);
});

test("a test result names what failed", () => {
  const base = { latencyMs: 4, mode: "controller", version: "0.1.0", protocol: 1, compatible: "yes", auth: "ok", error: null };
  assert.match(probeText({ ...base, reachable: true }), /4 ms.*controller mode.*compatible.*token accepted/);
  assert.equal(probeText({ ...base, reachable: false, error: "refused" }), "Not reachable: refused");
});

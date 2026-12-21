import assert from "node:assert/strict";
import test from "node:test";
import {
  changedFields,
  isIpOrCidr,
  joinTrust,
  riskyChanges,
  sourceLabel,
  splitTrust,
  validateAccess,
  validateTrust,
  type AccessState,
  type AccessValues,
} from "./access-settings-core.ts";

const values = (over: Partial<AccessValues> = {}): AccessValues => ({ publicOrigin: "", trustProxy: "", rpId: "", bypassLocalhost: "auto", ...over });

test("addresses and ranges are recognised", () => {
  for (const ok of ["10.0.0.0/8", "192.168.1.5", "::1", "fd00::/8", "2001:db8::1/64", "0.0.0.0/0"]) assert.ok(isIpOrCidr(ok), ok);
  for (const bad of ["", "10.0.0.0/33", "10.0.0/8", "300.1.1.1", "example.com", "10.0.0.1/8/8", "::1/129", "10.0.0.1/"]) assert.ok(!isIpOrCidr(bad), bad);
});

test("the trusted-proxy text follows the agent's rules", () => {
  for (const ok of ["", "off", "OFF", "1", "8", "loopback", "10.0.0.0/8, loopback", "192.168.1.5"]) assert.equal(validateTrust(ok), null, ok);
  for (const bad of ["9", "banana", "10.0.0.1,,nope", ",", "10.0.0.0/99"]) assert.notEqual(validateTrust(bad), null, bad);
});

test("each field of the form is checked, and several errors come back together", () => {
  assert.deepEqual(validateAccess(values({ publicOrigin: "https://adboard.example.com", trustProxy: "loopback", rpId: "example.com" })), {});
  assert.deepEqual(Object.keys(validateAccess(values({ publicOrigin: "adboard.example.com", trustProxy: "x", rpId: "https://example.com" }))), ["publicOrigin", "trustProxy", "rpId"]);
  for (const origin of ["https://adboard.example.com/path", "ftp://x.example.com", "https://u:p@x.example.com", "https://x.example.com/?a=1"]) {
    assert.ok(validateAccess(values({ publicOrigin: origin })).publicOrigin, origin);
  }
  assert.ok(validateAccess(values({ publicOrigin: "https://adboard.example.com", rpId: "other.org" })).rpId);
  // The environment's public address counts when this form does not set one.
  assert.equal(validateAccess(values({ rpId: "example.com" }), "adboard.example.com").rpId, undefined);
  assert.ok(validateAccess(values({ rpId: "other.org" }), "adboard.example.com").rpId);
});

test("the trusted-proxy form round-trips", () => {
  assert.deepEqual(splitTrust(""), { mode: "off", value: "" });
  assert.deepEqual(splitTrust("off"), { mode: "off", value: "" });
  assert.deepEqual(splitTrust("2"), { mode: "hops", value: "2" });
  assert.deepEqual(splitTrust("10.0.0.0/8,loopback"), { mode: "list", value: "10.0.0.0/8,loopback" });
  assert.equal(joinTrust("off", "ignored"), "");
  assert.equal(joinTrust("hops", " 2 "), "2");
});

test("only changed, unpinned fields are sent", () => {
  const saved = values({ trustProxy: "loopback" });
  assert.deepEqual(changedFields(saved, values({ trustProxy: "loopback" }), {}), {});
  assert.deepEqual(changedFields(saved, values({ trustProxy: "2", bypassLocalhost: "off" }), {}), { trustProxy: "2", bypassLocalhost: "off" });
  assert.deepEqual(changedFields(saved, values({ trustProxy: "2", publicOrigin: " https://a.example.com " }), { trustProxy: true }), { publicOrigin: "https://a.example.com" });
});

const state = (over: Partial<AccessState> = {}): AccessState => ({
  saved: values({ publicOrigin: "https://adboard.example.com" }),
  effective: { publicOrigin: "https://adboard.example.com", trustProxy: "", rpId: "", bypassMode: "auto", bypassEffective: false },
  sources: { publicOrigin: { kind: "saved" }, trustProxy: { kind: "default" }, rpId: { kind: "default" }, bypassLocalhost: { kind: "default" } },
  detected: { clientIp: "1.2.3.4", socketIp: "127.0.0.1", forwardedPresent: true, forwarded: "1.2.3.4", proxyTrusted: false, https: true, origin: "https://adboard.example.com", rpId: "adboard.example.com", viaBypass: false },
  passkeys: 1,
  warnings: [],
  ...over,
});

test("risky saves are flagged for a confirmation", () => {
  assert.deepEqual(riskyChanges(state(), { bypassLocalhost: "on" }), { bypassOn: true, passkeys: false });
  assert.deepEqual(riskyChanges(state(), { bypassLocalhost: "auto" }), { bypassOn: false, passkeys: false }, "automatic stays off while a public address is set");
  assert.equal(riskyChanges(state(), { bypassLocalhost: "off" }).bypassOn, false);
  // Removing the public address lets Automatic switch the bypass back on.
  assert.equal(riskyChanges(state(), { publicOrigin: "" }).bypassOn, true);
  assert.equal(riskyChanges(state(), { publicOrigin: "", trustProxy: "loopback" }).bypassOn, false);
  assert.equal(riskyChanges(state(), { rpId: "example.com" }).passkeys, true);
  assert.equal(riskyChanges(state(), { publicOrigin: "https://other.example.org" }).passkeys, true);
  assert.equal(riskyChanges(state(), { publicOrigin: "https://adboard.example.com" }).passkeys, false);
  assert.equal(riskyChanges(state({ passkeys: 0 }), { rpId: "example.com" }).passkeys, false);
});

test("sources read plainly", () => {
  assert.equal(sourceLabel({ kind: "env", name: "ADBOARD_TRUST_PROXY" }), "Set by ADBOARD_TRUST_PROXY on the ADBoard computer");
  assert.equal(sourceLabel({ kind: "saved" }), "Saved here");
  assert.equal(sourceLabel({ kind: "default" }), "Default");
});

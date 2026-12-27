import { test } from "node:test";
import assert from "node:assert/strict";
import { codeReady, groupSecret, recoveryCodesFile } from "./two-step.ts";

test("a key to be typed is shown in fours, without a space at the end", () => {
  assert.equal(groupSecret("ABCDEFGHIJ"), "ABCD EFGH IJ");
  assert.equal(groupSecret("ABCDEFGH"), "ABCD EFGH");
});

test("an app code or a recovery code can be sent, however it is typed", () => {
  for (const good of ["123456", " 123 456 ", "k7qm-2x9d-aaaa-0001", "K7QM2X9DAAAA0001"]) assert.equal(codeReady(good), true, good);
  for (const bad of ["", "12345", "1234567", "k7qm-2x9d", "abcdef"]) assert.equal(codeReady(bad), false, bad);
});

test("the saved file says what the codes are for", () => {
  const text = recoveryCodesFile("192.168.1.5:3848", ["a-1", "b-2"]);
  assert.match(text, /192\.168\.1\.5:3848/);
  assert.ok(text.endsWith("a-1\nb-2\n"));
});

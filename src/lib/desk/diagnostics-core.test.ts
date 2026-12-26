import assert from "node:assert/strict";
import { test } from "node:test";
import { filterProps, parseDiagnostics, rowsOf, show } from "./diagnostics-core.ts";

test("unknown stays unknown", () => {
  assert.equal(show(undefined), "—");
  assert.equal(show(0), "0");
  assert.equal(show(false), "no");
  assert.deepEqual(rowsOf({ uid: 2000 }, [["uid", "UID"], ["pid", "PID"]]), [["UID", "2000"], ["PID", "—"]]);
});

test("a bad answer is not diagnostics", () => {
  assert.equal(parseDiagnostics("nope"), null);
  assert.equal(parseDiagnostics("[1]"), null);
  assert.equal(parseDiagnostics('{"flags":{}}')?.flags !== undefined, true);
});

test("properties filter by either side", () => {
  const text = "[ro.a]: [Pixel]\n[ro.b]: [x]";
  assert.equal(filterProps(text, "pix"), "[ro.a]: [Pixel]");
  assert.equal(filterProps(text, ""), text);
});

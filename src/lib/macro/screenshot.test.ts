import { test } from "node:test";
import assert from "node:assert/strict";
import { cleanPart, discordLabel, insertWord, newScreenshot, previewPath, shotOfEvent, subfolderProblem, timeWords } from "./screenshot.ts";
import { actionSummary, changeKind, needsMatch, newFlow, newFlowStep, flowFromJson } from "./flow-core.ts";

test("a value cannot name another place", () => {
  for (const [value, safe] of [
    ["../../etc/passwd", "____etc_passwd"],
    ["..\\..\\boot", "____boot"],
    ["a:b", "a_b"],
    ["a\0b", "a_b"],
    ["....", "__"],
    [" . done. ", "done"],
    ["été 日本", "été 日本"],
    ["safe\u202egnp", "safegnp"],
  ]) {
    assert.equal(cleanPart(value), safe);
    const path = previewPath({ tag: "{v}", subfolder: "{v}/x" }, "S1", { v: value, ts: "now" });
    assert.ok(path.startsWith("Screenshots/S1/") && !path.includes("..") && path.split("/").length <= 5, path);
  }
  assert.equal(previewPath({ tag: "{a}", subfolder: "" }, "S1", { a: "{b}", b: "secret" }), "Screenshots/S1/{b}.png");
  assert.equal(previewPath({ tag: "con", subfolder: "LPT1" }, "S1", {}), "Screenshots/S1/_LPT1/_con.png");
  assert.ok(new TextEncoder().encode(previewPath({ tag: "{v}{v}{v}", subfolder: "" }, "S1", { v: "日本".repeat(99) })).length < 145);
});

test("the preview shows the default name and the folders", () => {
  const words = { model: "SM-G935F", macro: "Farm", step: "step 2", ...timeWords(new Date(2026, 0, 2, 3, 4, 5)) };
  assert.equal(previewPath({ tag: "", subfolder: "{model}/{date}" }, "R5", words), "Screenshots/R5/SM-G935F/2026-01-02/Farm_step 2_20260102-030405.png");
  assert.equal(previewPath({ tag: "{level}", subfolder: "" }, "R5", { ...words, level: "" }), "Screenshots/R5/20260102-030405.png");
  for (const good of ["", "{macro}/{date}", "a b/c"]) assert.equal(subfolderProblem(good), null, good);
  for (const bad of ["..", "a/../b", "/abs", "a//b", "a/", "a\\b", "C:/x", "a/b/c/d"]) assert.ok(subfolderProblem(bad), bad);
});

test("words go in at the cursor and not past the limit", () => {
  assert.deepEqual(insertWord("a_b", "ts", 2, 2, 20), { text: "a_{ts}b", at: 6 });
  assert.deepEqual(insertWord("abc", "ts", 0, 3, 20), { text: "{ts}", at: 4 });
  assert.equal(insertWord("abc", "model", 3, 3, 5), null);
});

test("outcomes are said in words, and only for a step that sends", () => {
  assert.equal(discordLabel({}), null);
  assert.equal(discordLabel({ discordStatus: "sent" })?.tone, "good");
  assert.deepEqual(discordLabel({ discordStatus: "failed", discordReason: "x" }), { text: "Discord failed", tone: "bad", why: "x" });
  assert.equal(discordLabel({ discordStatus: "something_new" })?.text, "Discord: something_new");
  const meta = { path: "Screenshots/R5/a.png", discordStatus: "sent" };
  assert.equal(shotOfEvent({ kind: "macro.failed", meta }), null);
  assert.equal(shotOfEvent({ kind: "macro.screenshot", meta })?.path, "Screenshots/R5/a.png");
  assert.equal(shotOfEvent({ kind: "macro.screenshot", host: "garage", meta })?.path, undefined, "the file is on the other computer");
});

test("a screenshot step keeps its settings through a file and a change of kind", () => {
  const action = { ...newScreenshot(), tag: "{model}", sendToDiscord: true, discordCooldownSecs: 30 };
  const step = newFlowStep("action", { action });
  assert.deepEqual(flowFromJson(JSON.stringify({ ...newFlow(), steps: [step] })).steps[0].action, action);
  assert.equal(needsMatch(action), false);
  assert.deepEqual(changeKind({ ...newFlowStep("act"), action }, "action").action, action);
  assert.match(actionSummary(action), /screenshot.*Discord/);
  assert.ok(!Object.keys(action).some((key) => /url|token|webhook/i.test(key)));
});

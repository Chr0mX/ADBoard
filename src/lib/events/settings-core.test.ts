import test from "node:test";
import assert from "node:assert/strict";
import { ACTION_LABEL, TRIGGER_LABEL, actionsFor, browserLabel, channelState, channelStateText, defaultRuleName, describeRule, describeScope, pauseLabel, pushSupport, ruleProblem, type Rule } from "./settings-core.ts";

test("a channel's row says whether it works", () => {
  const status = { sent: 3, failed: 1, lastOkAt: 10, lastErrorAt: 20, lastError: "timeout" };
  assert.equal(channelState(false, true, status), "unset");
  assert.equal(channelState(true, false, status), "off");
  assert.equal(channelState(true, true, status), "failing");
  assert.equal(channelState(true, true, { ...status, lastOkAt: 30 }), "on");
  assert.equal(channelState(true, true, undefined), "on");
  assert.equal(channelStateText("failing", status), "Failing, 3 sent");
  assert.equal(channelStateText("on", { sent: 0, failed: 0 }), "On");
});

test("why a browser cannot get notifications", () => {
  const ok = { secure: true, worker: true, push: true, ios: false, standalone: false };
  assert.equal(pushSupport(ok), "ok");
  assert.equal(pushSupport({ ...ok, secure: false, worker: false, push: false }), "insecure");
  assert.equal(pushSupport({ ...ok, ios: true, push: false }), "home-screen");
  assert.equal(pushSupport({ ...ok, ios: true, push: true, standalone: true }), "ok");
  assert.equal(pushSupport({ ...ok, push: false }), "unsupported");
});

test("browsers are named by what they are, not by what they claim to be like", () => {
  assert.equal(browserLabel("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Safari/537.36 Edg/140.0"), "Edge on Windows");
  assert.equal(browserLabel("Mozilla/5.0 (Linux; Android 15; SM-S721B) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Mobile Safari/537.36"), "Chrome on Android");
  assert.equal(browserLabel("Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1"), "Safari on iPhone");
  assert.equal(browserLabel("Mozilla/5.0 (X11; Linux x86_64; rv:130.0) Gecko/20100101 Firefox/130.0"), "Firefox on Linux");
  assert.equal(browserLabel(""), "Browser");
});

const rule: Rule = {
  id: "r",
  name: "R",
  enabled: true,
  trigger: { kind: "app.crashed", devices: [], groups: [] },
  action: { type: "relaunch" },
  cooldownSecs: 300,
  maxPerHour: 5,
};

test("a rule says what it does", () => {
  assert.equal(describeRule(rule, []), "When an app crashes: close and open it");
  assert.equal(describeRule({ ...rule, trigger: { ...rule.trigger, package: "com.game" } }, []), "When com.game crashes: close and open it");
  const script: Rule = { ...rule, trigger: { kind: "health.battery_hot", devices: [], groups: [] }, action: { type: "runScript", scriptId: "s" } };
  assert.equal(describeRule(script, [{ id: "s", name: "Cool down" }]), "When the battery is hot: play “Cool down”");
  assert.equal(describeRule(script, []), "When the battery is hot: play “a deleted script”");
  assert.equal(defaultRuleName(script, [{ id: "s", name: "Cool down" }]), "Cool down");
  assert.equal(defaultRuleName({ ...rule, action: { type: "relaunch", package: "com.game" } }, []), "Reopen com.game");
  assert.equal(defaultRuleName(rule, []), "Close and open an app");
  assert.equal(describeScope(rule, [], []), "Every phone");
  const scoped: Rule = { ...rule, trigger: { kind: "x", devices: ["a", "b", "c"], groups: ["g"] } };
  assert.equal(describeScope(scoped, [{ id: "a", name: "S24" }], [{ id: "g", name: "Rack" }]), "Rack, S24 and 2 more");
  assert.equal(pauseLabel(300), "5 minutes");
  assert.equal(pauseLabel(7200), "120 minutes");
});

test("a rule that cannot work is not saved", () => {
  assert.equal(ruleProblem(rule), null);
  assert.match(ruleProblem({ ...rule, trigger: { kind: "scrcpy.failed", devices: [], groups: [] } })!, /which app/);
  assert.match(ruleProblem({ ...rule, action: { type: "relaunch", package: "game; reboot" } })!, /package name/);
  assert.match(ruleProblem({ ...rule, action: { type: "runScript", scriptId: "" } })!, /script/);
  assert.match(ruleProblem({ ...rule, action: { type: "pauseMacro" } })!, /what to do/);
  assert.ok(actionsFor("macro.failed").includes("pauseMacro"));
  assert.deepEqual(actionsFor("device.disconnected"), ["reconnectAdb"]);
  // Every action can be chosen somewhere, and every label is used.
  const offered = new Set(Object.keys(TRIGGER_LABEL).flatMap(actionsFor));
  assert.deepEqual([...offered].sort(), Object.keys(ACTION_LABEL).sort());
});

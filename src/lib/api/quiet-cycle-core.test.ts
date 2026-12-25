import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { cycleLine, formatLeft, intervalMinutes, parsePeekSeconds, pollWhileWatched, secondsLeft, splitInterval } from "./quiet-cycle-core.ts";

test("a number and a unit make whole minutes in range", () => {
  assert.equal(intervalMinutes("90", "min"), 90);
  assert.equal(intervalMinutes("2", "h"), 120);
  assert.equal(intervalMinutes("1.5", "h"), 90);
  assert.equal(intervalMinutes("", "min"), 60);
  assert.equal(intervalMinutes("0", "h"), 60);
  assert.equal(intervalMinutes("abc", "min"), 60);
  assert.equal(intervalMinutes("-1", "h"), 60);
  assert.equal(intervalMinutes("0.2", "min"), 1);
  assert.equal(intervalMinutes("9999", "h"), 7 * 24 * 60);
});

test("saved minutes read back as hours when they are whole hours", () => {
  assert.deepEqual(splitInterval(120), { value: "2", unit: "h" });
  assert.deepEqual(splitInterval(90), { value: "90", unit: "min" });
  assert.deepEqual(splitInterval(45), { value: "45", unit: "min" });
  assert.deepEqual(splitInterval(60), { value: "1", unit: "h" });
});

test("time left reads as hours and minutes", () => {
  assert.equal(formatLeft(40), "40 s");
  assert.equal(formatLeft(15 * 60), "15 m");
  assert.equal(formatLeft(2 * 3600 + 41 * 60), "2 h 41 m");
  assert.equal(formatLeft(3 * 3600), "3 h");
  assert.equal(formatLeft(-5), "0 s");
});

test("the countdown runs from the agent's clock", () => {
  assert.equal(secondsLeft(1_100, 1_000, 5_000, 5_000), 100);
  assert.equal(secondsLeft(1_100, 1_000, 5_000, 15_000), 90);
  assert.equal(secondsLeft(1_100, 1_000, 5_000, 999_000), 0);
});

test("status line", () => {
  assert.equal(cycleLine("quiet", 9660), "Quiet now · screen on briefly in 2 h 41 m");
  assert.equal(cycleLine("peek", 2), "Screen on, still muted · quiet again in 2 s");
});

test("the screen-on time is 1 to 5 seconds, 3 by default", () => {
  assert.equal(parsePeekSeconds("3"), 3);
  assert.equal(parsePeekSeconds("1"), 1);
  assert.equal(parsePeekSeconds("5"), 5);
  assert.equal(parsePeekSeconds("0"), 3);
  assert.equal(parsePeekSeconds(""), 3);
  assert.equal(parsePeekSeconds("abc"), 3);
  assert.equal(parsePeekSeconds("99"), 5);
  assert.equal(parsePeekSeconds("2.4"), 2);
});

test("the Quiet Mode Loop toggle checks for 'no agent' with === null (same-origin is the empty string)", async () => {
  const { readFileSync } = await import("node:fs");
  const src = readFileSync(new URL("../../components/adboard/quiet-repeat.tsx", import.meta.url), "utf8");
  assert.ok(src.includes("agentBaseUrl() === null"));
  assert.ok(!/!agentBaseUrl\(\)/.test(src), "an empty base URL (the Windows pack) must not disable the toggle");
});

test("the loop's status is asked for once on first sight, then on a timer, then not at all", (t) => {
  t.mock.timers.enable({ apis: ["setInterval"] });
  let polls = 0;
  const watch = pollWhileWatched(() => void (polls += 1), 5000);
  const first = watch.subscribe(() => {});
  const second = watch.subscribe(() => {});
  assert.equal(polls, 1, "a second watcher asks nothing extra");
  watch.notify();
  assert.equal(polls, 1, "a new answer asks nothing");
  t.mock.timers.tick(10_000);
  assert.equal(polls, 3);
  first();
  second();
  t.mock.timers.tick(60_000);
  assert.equal(polls, 3, "nobody watching, nothing asked");
});

test("the hook subscribes with that one function, not one made on each render", () => {
  const hook = readFileSync(new URL("./quiet-cycle.ts", import.meta.url), "utf8");
  assert.match(hook, /useSyncExternalStore\(watch\.subscribe,/);
});

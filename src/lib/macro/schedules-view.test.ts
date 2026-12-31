import "../testing/tsx-loader.mjs";
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import type { MacroSchedule } from "./automation";

const v = await import("./schedules-view");
const { EVENT_AT, cronError, normalizeSchedules } = await import("./automation");

const timed = (part: Partial<MacroSchedule> = {}): MacroSchedule => ({ id: "s", target: { kind: "tab", tabId: "a" }, kind: "cron", cron: "0 8 * * *", at: 0, everyMinutes: 60, enabled: true, ...part });
const event = (on: "connected" | "crash" | "webhook", more = {}) => timed({ kind: "event", cron: undefined, at: EVENT_AT, event: { on, ...more } });
const date = (ms: number) => `<${ms}>`;

describe("words for a cron expression", () => {
  const said: Array<[string, string | null]> = [
    ["5 20 * * *", "Every day at 20:05"],
    ["0 8 * * 1-5", "Weekdays at 08:00"],
    ["0 10 * * 0,6", "Weekends at 10:00"],
    ["0 9 * * 1", "Mondays at 09:00"],
    ["0 9 * * mon,wed,fri", "Mon, Wed and Fri at 09:00"],
    ["0 8,20 * * *", "Every day at 08:00 and 20:00"],
    ["0 0 1 * *", "The 1st of the month at 00:00"],
    ["30 6 1,15 * *", "The 1st and 15th of the month at 06:30"],
    ["0 8 * 12 *", "Every day at 08:00 in December"],
    ["*/15 * * * *", "Every 15 minutes"],
    ["*/30 * * * *", "Every 30 minutes"],
    ["* * * * *", "Every minute"],
    ["0 * * * *", "Every hour"],
    ["@hourly", "Every hour"],
    ["20 * * * *", "Every hour at :20"],
    ["0 */2 * * *", "Every 2 hours"],
    ["0 8-20/2 * * *", "Every 2 hours, 08:00–20:00"],
    ["*/15 8-18 * * 1-5", "Every 15 minutes, 08:00–18:59 on weekdays"],
    // Either day field may match, uneven minutes: no short way to say it, so none is made up.
    ["0 9 1 * mon", null],
    ["1,7,40 * * * *", null],
    ["nonsense", null],
  ];
  for (const [expression, text] of said) it(`${expression} → ${text}`, () => assert.equal(v.describeCron(expression), text));

  it("every ready-made button is a right expression with words of its own", () => {
    for (const chip of v.CRON_CHIPS) {
      assert.equal(cronError(chip.cron), null, chip.label);
      assert.ok(v.describeCron(chip.cron), chip.label);
      assert.equal(v.chipFor(chip.cron), chip.cron);
    }
    assert.equal(v.chipFor("@hourly"), "0 * * * *");
    assert.equal(v.chipFor("5 5 * * *"), null);
  });
});

it("says when each kind runs, words first and the raw detail beside them", () => {
  assert.deepEqual(v.describeWhen(timed({ cron: "0 8 * * 1-5" }), date), { text: "Weekdays at 08:00", detail: "0 8 * * 1-5" });
  assert.deepEqual(v.describeWhen(timed({ kind: "every", at: 5 }), date), { text: "Every 60 min", detail: "from <5>" });
  assert.equal(v.describeWhen(timed({ kind: "once", at: 7 }), date).text, "Once, <7>");
  assert.equal(v.describeWhen(event("connected"), date).text, "When any phone connects · wait 10 s");
  assert.deepEqual(v.describeWhen(event("crash", { package: "com.example.game", delaySecs: 60, cooldownSecs: 3600 }), date), { text: "When com.example.game crashes · wait 1 min", detail: "not again for 1 h" });
  assert.equal(v.describeWhen(event("webhook"), date).text, "Webhook trigger");
  assert.match(v.describeWhen(timed({ cron: "61 * * * *" }), date).text, /mistake/);
});

it("counts down in the largest units that help", () => {
  const min = 60_000;
  assert.equal(v.countdown(20_000, 0), "any moment now");
  assert.equal(v.countdown(5 * min, 0), "in 5 min");
  assert.equal(v.countdown(125 * min, 0), "in 2 h 5 min");
  assert.equal(v.countdown(72 * 60 * min, 0), "in 3 days");
});

it("warns only when the two clocks differ", () => {
  assert.equal(v.clockNote(60, 60), null);
  assert.equal(v.clockNote(null, 60), null);
  assert.match(v.clockNote(480, -210)!, /UTC\+8.*UTC−3:30/);
});

it("warns about what would keep a schedule from doing anything", () => {
  const tabs = [
    { id: "a", name: "Farm", targetIds: ["p1"] },
    { id: "b", name: "Empty", targetIds: [] },
  ];
  const on = { tabs, phones: [{ id: "p1", status: "online" }], queueLength: 1 };
  const off = { ...on, phones: [{ id: "p1", status: "offline" }] };
  assert.deepEqual(v.targetWarnings(timed(), on), []);
  assert.match(v.targetWarnings(timed(), off)[0], /online/);
  assert.match(v.targetWarnings(timed({ target: { kind: "tab", tabId: "b" } }), on)[0], /No phones are ticked/);
  assert.match(v.targetWarnings(timed({ target: { kind: "tab", tabId: "gone" } }), on)[0], /deleted/);
  assert.match(v.targetWarnings(timed({ target: { kind: "queue" } }), { ...on, queueLength: 0 })[0], /queue is empty/);
  // The phone that connects is not online before.
  assert.deepEqual(v.targetWarnings(event("connected"), off), []);
});

it("tells active, paused and finished apart, and filters by kind", () => {
  const all = [timed({ id: "cron" }), timed({ id: "off", enabled: false }), timed({ id: "done", kind: "once", lastRunAt: 1 }), event("crash"), event("webhook")];
  assert.deepEqual(all.map(v.stateOf), ["active", "paused", "finished", "active", "active"]);
  const n = (filter: Parameters<typeof v.matchesFilter>[1]) => all.filter((s) => v.matchesFilter(s, filter)).length;
  assert.deepEqual(v.SCHEDULE_FILTERS.map((f) => n(f.id)), [5, 3, 3, 1, 1]);
});

it("reads the agent's note about the last run", () => {
  assert.deepEqual(v.lastRun("Skipped: no online phone ticked in “Farm”"), { state: "skipped", text: "no online phone ticked in “Farm”" });
  assert.equal(v.lastRun("Started “Farm”")!.state, "started");
  assert.equal(v.lastRun(undefined), null);
});

it("takes a cron time from the ADBoard computer's clock when it has one", () => {
  assert.equal(v.nextRunOf(timed(), 0, { "0 8 * * *": 42 }), 42);
  assert.equal(v.nextRunOf(timed({ enabled: false }), 0, { "0 8 * * *": 42 }), null);
  assert.equal(v.nextRunOf(event("webhook"), 0, {}), null);
});

it("a copy is off, has not run, and does not start the moment it is switched on", () => {
  const hour = 3_600_000;
  const copy = v.copyOf(timed({ kind: "every", at: 0, everyMinutes: 60, lastRunAt: 9, lastResult: "Started" }), "n", 10.5 * hour);
  assert.deepEqual([copy.id, copy.enabled, copy.lastRunAt, copy.lastResult, copy.at], ["n", false, undefined, undefined, 11 * hour]);
  assert.equal(v.copyOf(timed({ kind: "once", at: hour }), "n", 2 * hour).at, 25 * hour);
  assert.equal(v.copyOf(event("webhook"), "n", 5).at, EVENT_AT);
});

describe("the form", () => {
  const now = new Date(2027, 0, 5, 12, 0).getTime();
  const check = (part: object, more = {}) => v.problemsOf({ ...v.blankDraft(now, "tab:a"), ...part }, { now, tabIds: ["a"], ...more });

  it("starts with the macro it was opened for, and the starters", () => {
    assert.equal(v.blankDraft(now, "tab:a").target, "tab:a");
    assert.equal(v.blankDraft(now, "", "daily").cron, "0 8 * * *");
    assert.equal(v.blankDraft(now, "", "hourly").cron, "0 * * * *");
    assert.equal(v.blankDraft(now, "", "crash").when, "crash");
    assert.deepEqual(check({}), {});
  });

  it("says what is wrong", () => {
    assert.match(check({ target: "" }).target!, /Choose a macro/);
    assert.match(check({ target: "queue", when: "crash" }).target!, /not the queue/);
    assert.deepEqual(check({ target: "queue", when: "webhook" }), {});
    assert.match(check({ cron: "0 25 * * *" }).cron!, /Hour: 25 is out of range/);
    assert.equal(check({}, { cronProblem: "from the agent" }).cron, "from the agent");
    assert.match(check({ when: "once", at: v.toLocalInput(now - 3_600_000) }).at!, /over/);
    assert.match(check({ when: "once", at: "" }).at!, /date/);
    for (const every of ["0", "1441", "1.5", ""]) assert.ok(check({ when: "every", every }).every, every);
    assert.ok(check({ when: "connected", delay: "5" }).delay);
    assert.ok(check({ when: "connected", delay: "601" }).delay);
    assert.ok(check({ when: "webhook", cooldown: "9" }).cooldown);
    // One that already waits less than the form offers can still be edited.
    assert.equal(check({ when: "connected", delay: "0" }, { savedDelay: 0 }).delay, undefined);
  });

  it("saves what the agent and older ADBoards expect", () => {
    const draft = v.blankDraft(now, "tab:a");
    assert.deepEqual(v.fieldsOf({ ...draft, cron: " 5 20 * * * " }, now), { target: { kind: "tab", tabId: "a" }, kind: "cron", at: now, everyMinutes: 60, cron: "5 20 * * *" });
    const crash = v.fieldsOf({ ...draft, when: "crash", package: " com.game " }, now);
    assert.deepEqual(crash, { target: { kind: "tab", tabId: "a" }, kind: "event", at: EVENT_AT, everyMinutes: 60, event: { on: "crash", delaySecs: 10, cooldownSecs: 300, package: "com.game" } });
    // What is written comes back unchanged from the store's own check.
    assert.deepEqual(normalizeSchedules([{ ...crash, id: "x", enabled: true }])[0].event, crash.event);
    assert.deepEqual(v.fieldsOf({ ...draft, target: "queue", when: "webhook" }, now).event, { on: "webhook", cooldownSecs: 300 });
  });

  it("editing offers the next time of the same rhythm, and keeps the rest", () => {
    const s = timed({ kind: "every", at: now - 90 * 60_000, everyMinutes: 60 });
    assert.equal(new Date(v.draftOf(s, now).at).getTime(), now + 30 * 60_000);
    const back = v.fieldsOf(v.draftOf(event("crash", { package: "com.game", delaySecs: 0, cooldownSecs: 45 }), now), now);
    assert.deepEqual(back.event, { on: "crash", delaySecs: 0, cooldownSecs: 45, package: "com.game" });
  });
});

it("the key goes in a header, never in the address", () => {
  const line = v.webhookCurl("http://h/hooks/macro/x", "k3y");
  assert.match(line, /Authorization: Bearer k3y/);
  assert.ok(!line.includes("?key="));
});

it("only a Global Admin has Queue, Schedules and Phones, whatever is remembered", () => {
  assert.deepEqual(v.visibleMacroViews(true).map((x) => x.label), ["Macros", "Queue", "Schedules", "Phones"]);
  assert.deepEqual(v.visibleMacroViews(false).map((x) => x.label), ["Macros"]);
  assert.equal(v.macroViewFrom("schedules", true), "schedules");
  assert.equal(v.macroViewFrom("schedules", false), "macros");
  assert.equal(v.macroViewFrom("nonsense", true), "macros");
});

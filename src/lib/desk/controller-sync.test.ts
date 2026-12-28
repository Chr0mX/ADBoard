import assert from "node:assert/strict";
import { test } from "node:test";
import { canMove, choices, moveText, replacesNewer, safePicks, type SyncItem, type SyncState } from "./controller-sync.ts";

const item = (id: string, state: SyncState): SyncItem => ({
  kind: "macro",
  id,
  name: id,
  state,
  ...(state === "onlyThere" ? {} : { here: { digest: `h-${id}`, updatedAt: 1 } }),
  ...(state === "onlyHere" ? {} : { there: { digest: `t-${id}`, updatedAt: 2 } }),
});
const ALL = (["same", "onlyHere", "onlyThere", "newerHere", "newerThere", "different"] as const).map((s) => item(s, s));

test("only what is new or newer is ticked by itself", () => {
  assert.deepEqual([...safePicks(ALL, "pull")], ["macro:onlyThere", "macro:newerThere"]);
  assert.deepEqual([...safePicks(ALL, "push")], ["macro:onlyHere", "macro:newerHere"]);
});

test("nothing moves that is the same or not where it would come from", () => {
  assert.deepEqual(ALL.filter((i) => canMove(i, "pull")).map((i) => i.id), ["onlyThere", "newerHere", "newerThere", "different"]);
  assert.deepEqual(ALL.filter((i) => canMove(i, "push")).map((i) => i.id), ["onlyHere", "newerHere", "newerThere", "different"]);
});

test("replacing a newer copy has to be ticked, and is then said to the agent", () => {
  assert.deepEqual(ALL.filter((i) => replacesNewer(i, "pull")).map((i) => i.id), ["newerHere", "different"]);
  const sent = choices(ALL, new Set(["macro:onlyThere", "macro:newerHere", "macro:onlyHere"]), "pull");
  assert.deepEqual(sent, [
    { kind: "macro", id: "onlyThere", there: "t-onlyThere", overwrite: false },
    { kind: "macro", id: "newerHere", here: "h-newerHere", there: "t-newerHere", overwrite: true },
  ]);
  assert.match(moveText(ALL[3], "pull", "Desk"), /Older than the one here, and would replace it/);
  assert.match(moveText(ALL[4], "push", "Desk"), /Older than the one on Desk/);
  assert.match(moveText(ALL[4], "pull", "Desk"), /^Newer than the one here/);
});

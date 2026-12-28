import { test } from "node:test";
import assert from "node:assert/strict";
import { followerStatus, followersOf, newlyBehind } from "./status.ts";
import type { Follower, FollowSession } from "./store.ts";

const follower = (changes: Partial<Follower> = {}): Follower => ({ deviceId: "a", name: "A", state: "inStep", done: 2, reason: null, waitedMs: 0, unchecked: 0, ...changes });
const session = (followers: Follower[]): FollowSession => ({ id: "f", leaderId: "l", leaderName: "L", steps: 3, timeoutSecs: 15, similarity: 0.8, followers });

test("a follower's status says which step it is at and why it stopped", () => {
  assert.equal(followerStatus(follower()), "In step");
  assert.equal(followerStatus(follower({ state: "waiting", waitedMs: 100 })), "Step 3");
  assert.equal(followerStatus(follower({ state: "waiting", waitedMs: 6400 })), "Waiting at step 3 · 6 s");
  assert.equal(followerStatus(follower({ state: "behind", reason: "its screen did not match" })), "Fell behind at step 3: its screen did not match");
  assert.equal(followerStatus(follower({ unchecked: 1 })), "In step · 1 sent unchecked");
  assert.equal(followerStatus(follower({ state: "dropped", reason: "removed" })), "No longer following: removed");
});

test("falling behind is told once per step", () => {
  const behind = session([follower({ state: "behind" })]);
  assert.equal(newlyBehind(null, behind).length, 1);
  assert.equal(newlyBehind(behind, behind).length, 0);
  assert.equal(newlyBehind(behind, session([follower({ state: "behind", done: 3 })])).length, 1);
  assert.equal(newlyBehind(behind, null).length, 0);
});

test("offline phones and iPhones do not follow", () => {
  const phones = [{ status: "online" }, { status: "offline" }, { status: "online", platform: "ios" }, { status: "online", platform: "android" }];
  assert.equal(followersOf(phones, () => true).length, 2);
});

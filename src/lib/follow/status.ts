// What the follow panel says about each follower. Pure.

import type { Follower, FollowSession } from "./store";

/** The ticked phones that can follow: online Android phones the caller's own rules allow. */
export function followersOf<T extends { status: string; platform?: string }>(ticked: T[], allowed: (device: T) => boolean): T[] {
  return ticked.filter((d) => d.status === "online" && d.platform !== "ios" && allowed(d));
}

export function followerStatus(follower: Follower): string {
  const step = follower.done + 1;
  const unchecked = follower.unchecked > 0 ? ` · ${follower.unchecked} sent unchecked` : "";
  switch (follower.state) {
    case "inStep":
      return `In step${unchecked}`;
    case "waiting":
      return follower.waitedMs > 2000 ? `Waiting at step ${step} · ${Math.round(follower.waitedMs / 1000)} s${unchecked}` : `Step ${step}${unchecked}`;
    case "sending":
      return `Step ${step}${unchecked}`;
    case "behind":
      return `Fell behind at step ${step}: ${follower.reason ?? "its screen did not match"}`;
    case "dropped":
      return `No longer following: ${follower.reason ?? "removed"}`;
  }
}

/** Followers that have just stopped at a step. */
export function newlyBehind(before: FollowSession | null, now: FollowSession | null): Follower[] {
  if (!now) return [];
  return now.followers.filter(
    (f) => f.state === "behind" && !(before?.id === now.id && before.followers.some((b) => b.deviceId === f.deviceId && b.state === "behind" && b.done === f.done)),
  );
}

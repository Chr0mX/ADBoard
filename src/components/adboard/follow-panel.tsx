"use client";

import { useEffect, useRef, useSyncExternalStore } from "react";
import { Users } from "lucide-react";
import { toast } from "sonner";
import { useStoredString } from "@/hooks/use-stored-flag";
import { canControl } from "@/lib/access/access-core";
import { isAgentConfigured } from "@/lib/api/client";
import type { ControlMode, Device } from "@/lib/devices/types";
import { parseDisplayKey } from "@/lib/devices/virtual-display";
import { followerStatus, followersOf, newlyBehind } from "@/lib/follow/status";
import { commandFollower, followState, serverFollowState, startFollow, stopFollow, subscribeFollow } from "@/lib/follow/store";

const WAIT_KEY = "adboard-follow-wait";
const MATCH_KEY = "adboard-follow-match";
const WAITS = ["5", "15", "30", "60"];
const MATCHES = [
  { value: "0.7", label: "Loose" },
  { value: "0.8", label: "Normal" },
  { value: "0.9", label: "Strict" },
];
const SELECT = "h-9 rounded-md border border-[var(--pc-line)] bg-transparent px-1 text-meta text-[var(--pc-ink)]";

function useFollow() {
  return useSyncExternalStore(subscribeFollow, followState, serverFollowState);
}

/** Says when a follower stops, wherever the person is in the app. Mounted once by each app. */
export function FollowNotices() {
  const { session, error } = useFollow();
  const before = useRef(session);
  useEffect(() => {
    for (const follower of newlyBehind(before.current, session)) {
      toast.warning(`${follower.name} fell behind`, { description: followerStatus(follower) });
    }
    before.current = session;
  }, [session]);
  useEffect(() => {
    if (error) toast.error(error);
  }, [error]);
  return null;
}

/** Start and watch leader-and-followers, under the control modes. */
export function FollowPanel({
  devices,
  activeId,
  selectedIds,
  controlMode,
  onStarted,
}: {
  devices: Device[];
  activeId: string | null;
  selectedIds: Set<string>;
  controlMode: ControlMode;
  /** The leader is driven alone: the page switches to Selected. */
  onStarted: () => void;
}) {
  const { session, error } = useFollow();
  const [wait, setWait] = useStoredString(WAIT_KEY);
  const [match, setMatch] = useStoredString(MATCH_KEY);
  if (!isAgentConfigured()) return null;

  const waitValue = WAITS.includes(wait ?? "") ? wait! : "15";
  const matchValue = MATCHES.some((m) => m.value === match) ? match! : "0.8";

  if (!session) {
    const leader = devices.find((d) => d.id === activeId && d.status === "online" && canControl(d)) ?? null;
    const ticked = devices.filter((d) => selectedIds.has(d.id) && d.id !== leader?.id);
    // A follower is read with screenshots, which only a whole Android phone gives.
    const followers = followersOf(ticked, (d) => canControl(d) && parseDisplayKey(d.serial) === null);
    const left = ticked.length - followers.length;
    const ready = leader !== null && followers.length > 0;
    return (
      <section data-follow aria-label="Leader and followers" className="flex flex-col gap-1.5">
        <button
          type="button"
          className="pc-toggle pc-toggle-sm self-start"
          data-follow-start
          disabled={!ready}
          onClick={() => {
            onStarted();
            void startFollow(
              leader!.id,
              followers.map((d) => d.id),
              { timeoutSecs: Number(waitValue), similarity: Number(matchValue) },
            );
          }}
        >
          <Users className="size-4" aria-hidden />
          {ready ? `Lead ${followers.length} from ${leader.name}` : "Lead followers"}
        </button>
        {ticked.length === 0 ? (
          <p className="text-meta text-[var(--pc-muted)]">Tick the phones that should follow the focused one.</p>
        ) : (
          <>
            <p className="text-meta text-[var(--pc-muted)] [overflow-wrap:anywhere]">
              {ready ? "Each gets your input when its own screen shows the same thing." : "None of the ticked phones can follow."}
              {left > 0 && ready ? ` ${left} cannot follow (offline, view only, iPhone or virtual display).` : ""}
            </p>
            <div className="flex flex-wrap items-center gap-2 text-meta text-[var(--pc-muted)]">
              <label className="flex items-center gap-1">
                Wait
                <select className={SELECT} data-follow-wait value={waitValue} onChange={(e) => setWait(e.target.value)}>
                  {WAITS.map((value) => (
                    <option key={value} value={value}>
                      {value} s
                    </option>
                  ))}
                </select>
              </label>
              <label className="flex items-center gap-1">
                Match
                <select className={SELECT} data-follow-match value={matchValue} onChange={(e) => setMatch(e.target.value)}>
                  {MATCHES.map((m) => (
                    <option key={m.value} value={m.value}>
                      {m.label}
                    </option>
                  ))}
                </select>
              </label>
            </div>
          </>
        )}
        {error && (
          <p role="status" data-follow-error className="text-meta text-[var(--pc-warn)] [overflow-wrap:anywhere]">
            {error}
          </p>
        )}
      </section>
    );
  }

  const leading = controlMode === "selected" && activeId === session.leaderId;
  return (
    <section data-follow data-following aria-label="Leader and followers" className="flex flex-col gap-2 rounded-md border border-[var(--pc-line)] p-2">
      <div className="flex items-center justify-between gap-2">
        <p className="min-w-0 truncate text-sm font-medium">Leader: {session.leaderName}</p>
        <button type="button" className="pc-toggle pc-toggle-sm" data-follow-stop onClick={() => void stopFollow()}>
          Stop
        </button>
      </div>
      {!leading && (
        <p data-follow-paused className="text-meta text-[var(--pc-warn)]">
          Not leading: choose Selected and focus {session.leaderName}.
        </p>
      )}
      <ul className="flex flex-col gap-2">
        {session.followers.map((follower) => {
          const behind = follower.state === "behind";
          const held = behind || (follower.state === "waiting" && follower.waitedMs > 2000);
          return (
            <li key={follower.deviceId} data-follower={follower.deviceId} data-follower-state={follower.state} className="flex flex-col gap-1">
              <p className="flex items-baseline justify-between gap-2">
                <span className="min-w-0 truncate text-sm">{follower.name}</span>
                <span className="shrink-0 text-meta text-[var(--pc-muted)]">
                  {follower.done}/{session.steps}
                </span>
              </p>
              <p role="status" className={`text-meta [overflow-wrap:anywhere] ${behind ? "text-[var(--pc-warn)]" : "text-[var(--pc-muted)]"}`}>
                {followerStatus(follower)}
              </p>
              {follower.state !== "dropped" && (
                <div className="flex flex-wrap gap-1.5">
                  {behind && (
                    <button type="button" className="pc-toggle pc-toggle-sm" data-follow-retry onClick={() => void commandFollower(follower.deviceId, "retry")}>
                      Try again
                    </button>
                  )}
                  {held && (
                    <>
                      <button type="button" className="pc-toggle pc-toggle-sm" data-follow-send onClick={() => void commandFollower(follower.deviceId, "send")}>
                        Send anyway
                      </button>
                      <button type="button" className="pc-toggle pc-toggle-sm" data-follow-skip onClick={() => void commandFollower(follower.deviceId, "skip")}>
                        Skip step
                      </button>
                    </>
                  )}
                  <button type="button" className="pc-toggle pc-toggle-sm" data-follow-remove onClick={() => void commandFollower(follower.deviceId, "remove")}>
                    Remove
                  </button>
                </div>
              )}
            </li>
          );
        })}
      </ul>
      {error && (
        <p role="status" data-follow-error className="text-meta text-[var(--pc-warn)] [overflow-wrap:anywhere]">
          {error}
        </p>
      )}
    </section>
  );
}

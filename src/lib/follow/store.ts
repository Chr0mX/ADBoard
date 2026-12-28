// Leader and followers on this page: the running session, and the record of what the leader is given.
//
// The leader is driven over the usual input routes (lib/api/client.ts). The client tells this module about each of
// those calls; when one goes to the leader alone, it is passed on to the agent as a step for the followers, with a
// picture of what was on the leader's screen at that moment.

import { agentBaseUrl, agentFetch } from "@/lib/api/auth";
import { responseError } from "@/lib/api/http-error";
import type { Device, GestureStroke, NavAction, NormalizedPoint, PointerPhase } from "@/lib/devices/types";
import { capture, type Reference } from "./capture";
import { screenCut, strokeOf, touchCuts, type Sample } from "./geometry";

export type FollowerState = "inStep" | "waiting" | "sending" | "behind" | "dropped";
export type FollowerCommand = "retry" | "send" | "skip" | "remove";

export interface Follower {
  deviceId: string;
  name: string;
  state: FollowerState;
  done: number;
  reason: string | null;
  waitedMs: number;
  unchecked: number;
}

export interface FollowSession {
  id: string;
  leaderId: string;
  leaderName: string;
  steps: number;
  timeoutSecs: number;
  similarity: number;
  followers: Follower[];
}

export interface FollowState {
  session: FollowSession | null;
  /** Something the person should know: a step that was not passed on, a session that ended. */
  error: string | null;
}

type Step =
  | { kind: "gesture"; strokes: GestureStroke[] }
  | { kind: "nav"; action: NavAction["type"] }
  | { kind: "text"; text: string }
  | { kind: "key"; keycode: number; metastate: number };

const POLL_MS = 1000;
const IDLE: FollowState = { session: null, error: null };

let state: FollowState = IDLE;
const listeners = new Set<() => void>();
let timer: ReturnType<typeof setTimeout> | null = null;

function set(next: Partial<FollowState>) {
  const merged = { ...state, ...next };
  if (merged.session === state.session && merged.error === state.error) return;
  state = merged;
  for (const listener of listeners) listener();
  schedule();
}

function url(path = "") {
  return `${agentBaseUrl() ?? ""}/api/follow${path}`;
}

async function call<T>(path: string, init: RequestInit, failure: string): Promise<T> {
  const res = await agentFetch(url(path), {
    ...init,
    headers: init.body ? { "Content-Type": "application/json" } : undefined,
  });
  if (!res.ok) {
    // The session, or a phone in it, is gone: ask what is left.
    if (res.status === 404 && path !== "") await refreshFollow();
    throw await responseError(res, failure);
  }
  return (await res.json()) as T;
}

export async function refreshFollow() {
  if (agentBaseUrl() === null) return;
  try {
    const { session } = await call<{ session: FollowSession | null }>("", { cache: "no-store" }, "follow status failed");
    // The same answer keeps the same object, so nothing redraws for it.
    if (JSON.stringify(session) !== JSON.stringify(state.session)) set({ session });
  } catch {
    // The connection banner already says the agent cannot be reached; the next poll tries again.
  }
}

function schedule() {
  const wanted = state.session !== null && listeners.size > 0;
  if (!wanted) {
    if (timer) clearTimeout(timer);
    timer = null;
    return;
  }
  if (timer) return;
  timer = setTimeout(() => {
    void refreshFollow().finally(() => {
      timer = null;
      schedule();
    });
  }, POLL_MS);
}

export function subscribeFollow(listener: () => void) {
  const first = listeners.size === 0;
  listeners.add(listener);
  // A session started before a reload is taken up again.
  if (first) void refreshFollow();
  schedule();
  return () => {
    listeners.delete(listener);
    schedule();
  };
}

export const followState = () => state;
export const serverFollowState = () => IDLE;

export async function startFollow(leaderId: string, followerIds: string[], options: { timeoutSecs: number; similarity: number }) {
  set({ error: null });
  try {
    const session = await call<FollowSession>(
      "",
      { method: "POST", body: JSON.stringify({ leader: leaderId, targetIds: [leaderId, ...followerIds], ...options }) },
      "could not start following",
    );
    touch = null;
    set({ session });
  } catch (err) {
    set({ error: err instanceof Error ? err.message : "Could not start following." });
  }
}

export async function stopFollow() {
  const id = state.session?.id;
  if (!id) return;
  touch = null;
  set({ session: null, error: null });
  try {
    await call(`/${encodeURIComponent(id)}`, { method: "DELETE" }, "could not stop following");
    set({ error: null });
  } catch (err) {
    set({ error: err instanceof Error ? err.message : "Could not stop following." });
  }
}

export async function commandFollower(deviceId: string, action: FollowerCommand) {
  const id = state.session?.id;
  if (!id) return;
  try {
    const session = await call<FollowSession>(
      `/${encodeURIComponent(id)}/followers/${encodeURIComponent(deviceId)}`,
      { method: "POST", body: JSON.stringify({ action }) },
      "that did not work",
    );
    set({ session, error: null });
  } catch (err) {
    if (state.session) set({ error: err instanceof Error ? err.message : "That did not work." });
  }
}

/* ------------------------------ what the leader is given ------------------------------ */

/** One request at a time, so steps arrive in the order they were made. */
let posting: Promise<unknown> = Promise.resolve();

function post(sessionId: string, step: Step, references: Reference[]) {
  const send = async () => {
    if (state.session?.id !== sessionId) return;
    try {
      await call(`/${encodeURIComponent(sessionId)}/steps`, { method: "POST", body: JSON.stringify({ ...step, references }) }, "not passed on");
      set({ error: null });
    } catch (err) {
      if (state.session) set({ error: `The followers did not get the last step: ${err instanceof Error ? err.message : "request failed"}` });
    }
  };
  posting = posting.then(send, send);
}

/** The session, when this input goes to its leader and to nothing else. */
function leading(targets: Device[]) {
  const session = state.session;
  return session && targets.length === 1 && targets[0].id === session.leaderId ? { session, leader: targets[0] } : null;
}

/** What a call to the leader becomes once it is known whether the leader took it. */
export type Commit = (taken: boolean) => void;

const NOTHING: Commit = () => {};

/** The finger on the leader now. */
let touch: { sessionId: string; samples: Sample[]; references: Reference[] } | null = null;

export function watchPointer(targets: Device[], phase: PointerPhase, point: NormalizedPoint): Commit {
  const lead = leading(targets);
  if (!lead || phase === "hover" || phase === "leave") return NOTHING;
  const sample = { at: performance.now(), point };
  if (phase === "down") {
    // Now, before the leader reacts to it.
    const current = { sessionId: lead.session.id, samples: [sample], references: capture(lead.leader.serial, (w, h) => touchCuts(point, w, h)) };
    touch = current;
    return (taken) => {
      if (!taken && touch === current) touch = null;
    };
  }
  const current = touch;
  if (!current) return NOTHING;
  if (phase === "cancel") {
    touch = null;
    return NOTHING;
  }
  current.samples.push(sample);
  if (phase !== "up") return NOTHING;
  touch = null;
  return (taken) => {
    const stroke = strokeOf(current.samples);
    if (taken && stroke) post(current.sessionId, { kind: "gesture", strokes: [stroke] }, current.references);
  };
}

function watch(targets: Device[], step: Step, references: (serial: string) => Reference[]): Commit {
  const lead = leading(targets);
  if (!lead) return NOTHING;
  const pictures = references(lead.leader.serial);
  return (taken) => {
    if (taken) post(lead.session.id, step, pictures);
  };
}

const wholeScreen = (serial: string) => capture(serial, () => [screenCut()]);

export const watchGesture = (targets: Device[], strokes: GestureStroke[]) => {
  const first = strokes[0]?.points[0];
  return watch(targets, { kind: "gesture", strokes }, (serial) => (first ? capture(serial, (w, h) => touchCuts(first, w, h)) : []));
};
export const watchNav = (targets: Device[], action: NavAction["type"]) => watch(targets, { kind: "nav", action }, wholeScreen);
export const watchText = (targets: Device[], text: string) => watch(targets, { kind: "text", text }, wholeScreen);
export const watchKey = (targets: Device[], keycode: number, metastate: number) => watch(targets, { kind: "key", keycode, metastate }, wholeScreen);

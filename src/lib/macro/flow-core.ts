/**
 * The studio's pure logic: defaults, step summaries, mapping a pointer onto the
 * phone's screen, and turning a recorded gesture into a step. It runs nothing;
 * runs happen on the agent.
 *
 * Pure module: no React, no browser APIs, so it runs under `node --test`.
 */
import type { Flow, FlowAction, FlowMatch, FlowPoint, FlowRoi, FlowStep, FlowStepKind, FlowTransition } from "./flow-types.ts";

/** The schema version this studio writes (the agent's `flow::schema::SCHEMA`). */
export const FLOW_SCHEMA = 2;
export const MAX_FLOW_STEPS = 200;
export const FLOW_KEYS = [
  "HOME", "BACK", "APP_SWITCH", "ENTER", "DEL", "FORWARD_DEL", "TAB", "SPACE", "ESCAPE", "SEARCH", "MENU",
  "DPAD_UP", "DPAD_DOWN", "DPAD_LEFT", "DPAD_RIGHT", "DPAD_CENTER", "PAGE_UP", "PAGE_DOWN", "MOVE_HOME", "MOVE_END",
  "VOLUME_UP", "VOLUME_DOWN", "VOLUME_MUTE", "MEDIA_PLAY_PAUSE", "SLEEP", "WAKEUP",
];

/** Where a pointer must move to count as a swipe, in CSS pixels. */
const SWIPE_PX = 16;
/** Held this long without moving is a long press. */
export const HOLD_MS = 500;
const MIN_SWIPE_MS = 50;
const MAX_PRESS_MS = 10_000;

const clamp = (v: number, lo = 0, hi = 1) => Math.min(hi, Math.max(lo, v));
const round3 = (v: number) => Math.round(v * 1000) / 1000;
const point = (p: FlowPoint): FlowPoint => ({ x: round3(clamp(p.x)), y: round3(clamp(p.y)) });

export function newMatch(texts: string[] = []): FlowMatch {
  return { texts, mode: "fuzzy", caseSensitive: false, minConfidence: 0, minSimilarity: 0.85 };
}

let counter = 0;
export function flowStepId(): string {
  counter = (counter + 1) % 1_000_000;
  return `s-${Date.now().toString(36)}-${counter.toString(36)}${Math.random().toString(36).slice(2, 5)}`;
}

export function newFlowStep(kind: FlowStepKind, patch: Partial<FlowStep> = {}): FlowStep {
  const step: FlowStep = {
    id: flowStepId(),
    label: "",
    enabled: true,
    kind,
    pollMs: 500,
    timeoutMs: 15_000,
    retries: 0,
    backoffMs: 1000,
    delayMs: 300,
    onSuccess: { go: "next" },
    onTimeout: { go: "fail" },
    onError: { go: "fail" },
  };
  if (kind === "act") Object.assign(step, { match: newMatch(), action: { type: "tapMatch", offset: { x: 0, y: 0 } } });
  if (kind === "assert") Object.assign(step, { match: newMatch(), expect: "present" });
  if (kind === "action") Object.assign(step, { action: { type: "key", key: "BACK" } });
  if (kind === "branch") Object.assign(step, { rules: [{ label: "", match: newMatch(), then: { go: "next" } }] });
  return { ...step, ...patch };
}

/** A new flow tab: it plays once (its own loops come from "go to step"). */
export const FLOW_TAB = () => ({ flow: newFlow(), stop: { mode: "cycles" as const, seconds: 300, cycles: 1 } });

export function newFlow(): Flow {
  return { schema: FLOW_SCHEMA, revision: 1, limits: { maxSteps: 200, maxRuntimeMs: 600_000, maxFrameAgeMs: 5000 }, steps: [] };
}

/** `step` as `kind`, keeping what still applies (the agent refuses leftovers). */
export function changeKind(step: FlowStep, kind: FlowStepKind): FlowStep {
  const fresh = newFlowStep(kind, { id: step.id, label: step.label, enabled: step.enabled, timeoutMs: step.timeoutMs, pollMs: step.pollMs, retries: step.retries, backoffMs: step.backoffMs, delayMs: step.delayMs, onSuccess: step.onSuccess, onTimeout: step.onTimeout, onError: step.onError });
  if ((kind === "act" || kind === "assert") && step.match) fresh.match = step.match;
  if ((kind === "act" || kind === "assert") && step.roi) fresh.roi = step.roi;
  if (kind === "branch" && step.match) fresh.rules = [{ label: "", match: step.match, ...(step.roi ? { roi: step.roi } : {}), then: { go: "next" } }];
  if (kind === "action" && step.action && step.action.type !== "tapMatch" && step.action.type !== "longPressMatch") fresh.action = step.action;
  return fresh;
}

export function enabledSteps(flow: Flow): FlowStep[] {
  return flow.steps.filter((s) => s.enabled);
}

const quoted = (texts: string[]) => {
  const list = texts.map((t) => t.trim()).filter(Boolean);
  if (list.length === 0) return "…";
  return list.length === 1 ? `“${list[0]}”` : `“${list[0]}” +${list.length - 1}`;
};

const KIND_LABEL: Record<FlowStepKind, string> = { act: "Wait and act", assert: "Check text", action: "Action", branch: "Branch" };

export function flowStepTitle(step: FlowStep): string {
  return step.label.trim() || KIND_LABEL[step.kind];
}

export function actionSummary(action: FlowAction | undefined): string {
  if (!action) return "";
  const pct = (p: FlowPoint) => `${Math.round(p.x * 100)}%, ${Math.round(p.y * 100)}%`;
  switch (action.type) {
    case "tapMatch":
      return "tap it";
    case "longPressMatch":
      return "long press it";
    case "tap":
      return `${action.durationMs >= HOLD_MS ? "hold" : "tap"} ${pct(action.point)}`;
    case "swipe":
      return `swipe ${pct(action.from)} → ${pct(action.to)}`;
    case "text":
      return `type “${action.value.length > 24 ? `${action.value.slice(0, 24)}…` : action.value}”`;
    case "key":
      return `press ${action.key}`;
    case "openApp":
      return `open ${action.packageName || "an app"}`;
    case "wait":
      return `wait ${action.ms / 1000} s`;
    case "none":
      return "continue";
  }
}

export function transitionLabel(t: FlowTransition, steps: FlowStep[]): string {
  if (t.go === "step") {
    const at = steps.findIndex((s) => s.id === t.stepId);
    return at >= 0 ? `go to ${at + 1}` : "go to a deleted step";
  }
  return t.go === "end" ? "done" : t.go === "fail" ? "fail" : "next";
}

/** One line for the step list. */
export function flowStepSummary(step: FlowStep, steps: FlowStep[]): string {
  const wait = step.timeoutMs > 0 ? ` · ${step.timeoutMs / 1000} s` : "";
  const retries = step.retries > 0 ? ` ×${step.retries + 1}` : "";
  const otherwise = step.onTimeout.go !== "fail" ? ` · else ${transitionLabel(step.onTimeout, steps)}` : "";
  const then = step.onSuccess.go !== "next" ? ` · then ${transitionLabel(step.onSuccess, steps)}` : "";
  switch (step.kind) {
    case "act":
      return `${quoted(step.match?.texts ?? [])} → ${actionSummary(step.action)}${wait}${retries}${then}${otherwise}`;
    case "assert":
      return `${quoted(step.match?.texts ?? [])} ${step.expect === "absent" ? "is gone" : "is shown"}${wait}${retries}${then}${otherwise}`;
    case "branch":
      return `${(step.rules ?? []).map((r) => `${quoted(r.match.texts)} ${transitionLabel(r.then, steps)}`).join(", ")}${wait}${otherwise}`;
    case "action":
      return `${actionSummary(step.action)}${then}`;
  }
}

/** Where the picture of `content` size sits inside a box that letterboxes it. */
export function contentRect(boxWidth: number, boxHeight: number, contentWidth: number, contentHeight: number) {
  // `object-fit: contain`: one scale for both axes, centred.
  const scale = boxWidth > 0 && boxHeight > 0 && contentWidth > 0 && contentHeight > 0 ? Math.min(boxWidth / contentWidth, boxHeight / contentHeight) : 0;
  const width = contentWidth * scale;
  const height = contentHeight * scale;
  return { left: (boxWidth - width) / 2, top: (boxHeight - height) / 2, width, height };
}

/**
 * A pointer position → 0–1 of the phone's screen, or null outside the picture.
 * `rect` is the element's `getBoundingClientRect()` (CSS pixels, so device pixel
 * ratio and page zoom cancel out).
 */
export function screenPoint(
  clientX: number,
  clientY: number,
  rect: { left: number; top: number; width: number; height: number },
  contentWidth: number,
  contentHeight: number,
): FlowPoint | null {
  const content = contentRect(rect.width, rect.height, contentWidth, contentHeight);
  if (content.width <= 0 || content.height <= 0) return null;
  const x = (clientX - rect.left - content.left) / content.width;
  const y = (clientY - rect.top - content.top) / content.height;
  // Half a pixel of slack for rounding at the edges.
  const slack = 0.5 / Math.min(content.width, content.height);
  if (x < -slack || x > 1 + slack || y < -slack || y > 1 + slack) return null;
  return { x: clamp(x), y: clamp(y) };
}

export type Gesture =
  | { type: "tap"; at: FlowPoint }
  | { type: "hold"; at: FlowPoint; durationMs: number }
  | { type: "swipe"; from: FlowPoint; to: FlowPoint; durationMs: number };

/** What a press from `from` to `to` over `ms` was; `movedPx` is how far the pointer went. */
export function classifyGesture(from: FlowPoint, to: FlowPoint, ms: number, movedPx: number): Gesture {
  if (movedPx >= SWIPE_PX) return { type: "swipe", from: point(from), to: point(to), durationMs: Math.round(clamp(ms, MIN_SWIPE_MS, MAX_PRESS_MS)) };
  if (ms >= HOLD_MS) return { type: "hold", at: point(from), durationMs: Math.round(clamp(ms, HOLD_MS, MAX_PRESS_MS)) };
  return { type: "tap", at: point(from) };
}

/** The rectangle between two corners. */
export function rectBetween(a: FlowPoint, b: FlowPoint): FlowRoi {
  const x = clamp(Math.min(a.x, b.x));
  const y = clamp(Math.min(a.y, b.y));
  return { x: round3(x), y: round3(y), width: round3(clamp(Math.max(a.x, b.x)) - x), height: round3(clamp(Math.max(a.y, b.y)) - y) };
}

/** `box` grown by `by` on every side, kept on the screen. */
export function grow(box: FlowRoi, byX: number, byY: number): FlowRoi {
  return rectBetween({ x: box.x - byX, y: box.y - byY }, { x: box.x + box.width + byX, y: box.y + box.height + byY });
}

/** The default area read around a click. */
export function boxAround(p: FlowPoint): FlowRoi {
  return grow({ x: p.x, y: p.y, width: 0, height: 0 }, 0.3, 0.06);
}

export interface ReadLine {
  text: string;
  box: FlowRoi;
  confidence?: number | null;
}

const contains = (box: FlowRoi, p: FlowPoint) => p.x >= box.x && p.x <= box.x + box.width && p.y >= box.y && p.y <= box.y + box.height;

/** The line under `p`, else the closest one within a finger's width. */
export function lineAt(lines: ReadLine[], p: FlowPoint): ReadLine | null {
  const distance = (box: FlowRoi) => Math.hypot(Math.max(box.x - p.x, 0, p.x - box.x - box.width), Math.max(box.y - p.y, 0, p.y - box.y - box.height));
  const near = lines.map((line) => ({ line, d: distance(line.box) })).filter((n) => n.d <= 0.05);
  near.sort((a, b) => a.d - b.d);
  return near[0]?.line ?? null;
}

/** Room around a text so it is still found when it sits a little elsewhere. */
export function areaForLine(box: FlowRoi): FlowRoi {
  return grow(box, 0.08, 0.04);
}

/**
 * The step a recorded gesture becomes. On a text: wait for that text, then
 * touch it (offset from its center when the click was beside it). Elsewhere, or
 * for a swipe: touch the fixed spot.
 */
export function stepFromGesture(gesture: Gesture, line: ReadLine | null): FlowStep {
  if (gesture.type === "swipe") {
    return newFlowStep("action", { action: { type: "swipe", from: gesture.from, to: gesture.to, durationMs: gesture.durationMs } });
  }
  const at = gesture.at;
  if (line) {
    const center = { x: line.box.x + line.box.width / 2, y: line.box.y + line.box.height / 2 };
    const offset = contains(line.box, at) ? { x: 0, y: 0 } : { x: round3(at.x - center.x), y: round3(at.y - center.y) };
    const action: FlowAction = gesture.type === "hold" ? { type: "longPressMatch", offset, durationMs: gesture.durationMs } : { type: "tapMatch", offset };
    return newFlowStep("act", { match: newMatch([line.text]), roi: areaForLine(line.box), action });
  }
  return newFlowStep("action", { action: { type: "tap", point: at, durationMs: gesture.type === "hold" ? gesture.durationMs : 50 } });
}

export function moveStep(flow: Flow, id: string, delta: -1 | 1): Flow {
  const at = flow.steps.findIndex((s) => s.id === id);
  const to = at + delta;
  if (at < 0 || to < 0 || to >= flow.steps.length) return flow;
  const steps = [...flow.steps];
  [steps[at], steps[to]] = [steps[to], steps[at]];
  return { ...flow, steps };
}

/** Insert after `after` (else at the end). */
export function insertStep(flow: Flow, step: FlowStep, after: string | null): Flow {
  const at = flow.steps.findIndex((s) => s.id === after);
  const steps = [...flow.steps];
  steps.splice(at < 0 ? steps.length : at + 1, 0, step);
  return { ...flow, steps };
}

export function patchStep(flow: Flow, id: string, change: Partial<FlowStep>): Flow {
  return { ...flow, steps: flow.steps.map((s) => (s.id === id ? { ...s, ...change } : s)) };
}

export function duplicateStep(flow: Flow, id: string): { flow: Flow; id: string | null } {
  const step = flow.steps.find((s) => s.id === id);
  if (!step || flow.steps.length >= MAX_FLOW_STEPS) return { flow, id: null };
  const copy: FlowStep = { ...(JSON.parse(JSON.stringify(step)) as FlowStep), id: flowStepId() };
  return { flow: insertStep(flow, copy, id), id: copy.id };
}

/** A file holding a flow: the flow itself, or an exported macro with one. */
export function flowFromJson(text: string): Flow {
  let parsed: unknown;
  try {
    parsed = JSON.parse(text.replace(/^﻿/, ""));
  } catch {
    throw new Error("That file is not JSON");
  }
  const object = parsed as { flow?: unknown; tabs?: Array<{ flow?: unknown }>; steps?: unknown; schema?: unknown };
  const flow = (object?.schema !== undefined ? object : (object?.flow ?? object?.tabs?.find((t) => t?.flow)?.flow)) as Flow | undefined;
  if (!flow || typeof flow !== "object" || !Array.isArray(flow.steps)) throw new Error("There is no flow in that file");
  return flow;
}

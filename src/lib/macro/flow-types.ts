/**
 * The flow macro schema (v2) as the web sees it. The agent owns it
 * (`crates/adboard-agent/src/flow/schema.rs`) and is the only judge of what is
 * valid (`/api/macro/validate`); these types only let the studio edit it.
 */

/** 0–1 of the screen (offsets from a match: −1…1). */
export interface FlowPoint {
  x: number;
  y: number;
}

/** A rectangle as 0–1 of the screen. */
export interface FlowRoi {
  x: number;
  y: number;
  width: number;
  height: number;
}

export type FlowStepKind = "act" | "assert" | "action" | "branch";
export type FlowMatchMode = "contains" | "exact" | "regex" | "fuzzy";

export interface FlowMatch {
  texts: string[];
  mode: FlowMatchMode;
  caseSensitive: boolean;
  minConfidence: number;
  minSimilarity: number;
}

export type FlowAction =
  | { type: "tapMatch"; offset: FlowPoint }
  | { type: "longPressMatch"; offset: FlowPoint; durationMs: number }
  | { type: "tap"; point: FlowPoint; durationMs: number }
  | { type: "swipe"; from: FlowPoint; to: FlowPoint; durationMs: number }
  | { type: "text"; value: string }
  | { type: "key"; key: string }
  | { type: "openApp"; packageName: string; activity: string; restart: boolean }
  | { type: "wait"; ms: number }
  | { type: "none" };

export type FlowActionType = FlowAction["type"];

export interface FlowTransition {
  go: "next" | "step" | "end" | "fail";
  stepId?: string;
}

export interface FlowRule {
  label: string;
  roi?: FlowRoi;
  match: FlowMatch;
  then: FlowTransition;
}

export interface FlowStep {
  id: string;
  label: string;
  enabled: boolean;
  kind: FlowStepKind;
  roi?: FlowRoi;
  match?: FlowMatch;
  expect?: "present" | "absent";
  action?: FlowAction;
  rules?: FlowRule[];
  pollMs: number;
  timeoutMs: number;
  retries: number;
  backoffMs: number;
  delayMs: number;
  onSuccess: FlowTransition;
  onTimeout: FlowTransition;
  onError: FlowTransition;
}

export interface FlowLimits {
  maxSteps: number;
  maxRuntimeMs: number;
  maxFrameAgeMs: number;
}

export interface Flow {
  schema: number;
  revision: number;
  limits: FlowLimits;
  steps: FlowStep[];
}

export interface FlowIssue {
  level: "error" | "warning";
  stepId?: string;
  field: string;
  message: string;
}

/** One thing a flow run did (`ServerEvent::MacroFlow`). */
export interface FlowEvent {
  runId: string;
  deviceId: string;
  macroId: string;
  revision: number;
  state: "step" | "looking" | "matched" | "action" | "retrying" | "finished" | string;
  dryRun: boolean;
  stepId?: string;
  stepNumber: number;
  cycle: number;
  executed: number;
  matched?: string;
  similarity?: number;
  confidence?: number;
  roi?: FlowRoi;
  box?: FlowRoi;
  target?: FlowPoint;
  targetTo?: FlowPoint;
  action?: string;
  retry: number;
  frameAgeMs?: number;
  elapsedMs: number;
  reason?: string;
  detail?: string;
}

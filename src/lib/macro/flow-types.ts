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

/** What a step looks with: text read from the picture, a small picture, or an element the Android app lists. */
export type FlowFind = "ocr" | "templateMatch" | "uiNode";

/** A picture cut from a phone's screen (`POST /api/macro/template`). */
export interface FlowTemplate {
  /** PNG, base64, without the `data:` part. */
  image: string;
  screenWidth: number;
  screenHeight: number;
  minSimilarity: number;
  /** How much larger or smaller than expected it may be (0.1 is 10 %). */
  scaleTolerance: number;
}

/** An element of the app: everything given has to fit. */
export interface FlowNode {
  text: string;
  contentDesc: string;
  resourceId: string;
  mode: Exclude<FlowMatchMode, "fuzzy">;
  caseSensitive: boolean;
}

/** Where a step or a branch rule looks, and for what. */
export interface FlowLook {
  roi?: FlowRoi;
  /** Missing: text. */
  find?: FlowFind;
  /** The texts; with `uiNode`, looked for by OCR when the element is not there. */
  match?: FlowMatch;
  template?: FlowTemplate;
  node?: FlowNode;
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
  | { type: "saveText"; variable: string }
  | {
      type: "screenshot";
      tag: string;
      subfolder: string;
      reuseFrame: boolean;
      sendToDiscord: boolean;
      discordCaption: string;
      discordCooldownSecs: number;
      ignoreQuietHours: boolean;
    }
  | { type: "none" };

export type FlowActionType = FlowAction["type"];

export interface FlowTransition {
  go: "next" | "step" | "end" | "fail";
  stepId?: string;
}

export interface FlowRule extends FlowLook {
  label: string;
  then: FlowTransition;
}

export interface FlowStep extends FlowLook {
  id: string;
  label: string;
  enabled: boolean;
  kind: FlowStepKind;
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

/** A picture a screenshot step kept, or would keep in a dry run. */
export interface FlowScreenshot {
  /** Missing in a dry run. */
  id?: string;
  stepId: string;
  /** Inside Files: `Screenshots/<serial>/…`. */
  path: string;
  tag: string;
  at: number;
  bytes?: number;
  /** Missing when the step does not send to Discord. */
  discordStatus?: "queued" | "sent" | "failed" | "skipped" | "quiet_hours" | "rate_limited" | "remote_agent_unsupported" | "would_send" | string;
  discordReason?: string;
}

/** One thing a flow run did (`ServerEvent::MacroFlow`). */
export interface FlowEvent {
  runId: string;
  deviceId: string;
  macroId: string;
  revision: number;
  state: "step" | "looking" | "matched" | "saved" | "action" | "screenshot" | "retrying" | "finished" | string;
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
  /** The values saved so far, when one was just saved. */
  vars?: Record<string, string>;
  /** Set on `screenshot`. */
  screenshot?: FlowScreenshot;
}

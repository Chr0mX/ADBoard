"use client";

import { useRef, useState } from "react";
import { ArrowDown, ArrowUp, Copy, Download, GitBranch, MousePointerClick, Play, ScanText, Trash2, Upload, Zap } from "lucide-react";
import { Switch } from "@/components/ui/switch";
import { Checkbox } from "@/components/ui/checkbox";
import { safeFileStem } from "@/lib/adboard-files";
import { saveTextFile } from "@/lib/api/download";
import type { MacroTab } from "@/lib/macro/core";
import { phoneRun, startPhone, useRunVersion } from "@/lib/macro/runs";
import type { Device } from "@/lib/devices/types";
import {
  FLOW_KEYS,
  MAX_FLOW_STEPS,
  changeKind,
  duplicateStep,
  flowFromJson,
  flowStepSummary,
  flowStepTitle,
  insertStep,
  moveStep,
  newFlowStep,
  newMatch,
  patchStep,
} from "@/lib/macro/flow-core";
import type { FlowAction, FlowActionType, FlowIssue, FlowMatch, FlowRoi, FlowRule, FlowStep, FlowStepKind, FlowTransition } from "@/lib/macro/flow-types";
import { cn } from "@/lib/utils";
import { Card, GhostButton, IconButton, NumField, Segmented, stepColor } from "@/components/adboard/macros/fields";
import { fieldClass } from "@/components/adboard/macros/text-step";
import { useFlowDraft, useFlowIssues } from "@/components/adboard/macros/flow-draft";

const selectClass = cn(fieldClass, "h-11 bg-[var(--pc-paper)]");
const labelClass = "flex min-w-0 flex-col gap-1 text-xs text-[var(--pc-muted)]";

const pct = (v: number) => Math.round(v * 100);
const unit = (n: number) => n / 100;

const KIND_OPTIONS: Array<{ id: FlowStepKind; label: string }> = [
  { id: "act", label: "Wait for text, then act" },
  { id: "assert", label: "Check text (confirm it worked)" },
  { id: "action", label: "Act without reading" },
  { id: "branch", label: "Branch on what is shown" },
];

const ACTION_LABEL: Record<FlowActionType, string> = {
  tapMatch: "Tap the text",
  longPressMatch: "Long press the text",
  tap: "Tap a spot",
  swipe: "Swipe",
  text: "Type text",
  key: "Press a key",
  openApp: "Open an app",
  wait: "Wait",
  none: "Nothing (just wait for it)",
};

function newAction(type: FlowActionType): FlowAction {
  const middle = { x: 0.5, y: 0.5 };
  switch (type) {
    case "tapMatch":
      return { type, offset: { x: 0, y: 0 } };
    case "longPressMatch":
      return { type, offset: { x: 0, y: 0 }, durationMs: 800 };
    case "tap":
      return { type, point: middle, durationMs: 50 };
    case "swipe":
      return { type, from: { x: 0.5, y: 0.75 }, to: { x: 0.5, y: 0.25 }, durationMs: 300 };
    case "text":
      return { type, value: "" };
    case "key":
      return { type, key: "BACK" };
    case "openApp":
      return { type, packageName: "", activity: "", restart: false };
    case "wait":
      return { type, ms: 1000 };
    case "none":
      return { type };
  }
}

function TransitionField({ label, value, steps, self, onChange }: { label: string; value: FlowTransition; steps: FlowStep[]; self: string; onChange: (t: FlowTransition) => void }) {
  const encoded = value.go === "step" ? `step:${value.stepId ?? ""}` : value.go;
  return (
    <label className={labelClass}>
      {label}
      <select
        value={encoded}
        onChange={(event) => {
          const next = event.target.value;
          onChange(next.startsWith("step:") ? { go: "step", stepId: next.slice(5) } : { go: next as FlowTransition["go"] });
        }}
        className={selectClass}
      >
        <option value="next">Next step</option>
        <optgroup label="Go to step">
          {steps.map((s, i) => (
            <option key={s.id} value={`step:${s.id}`} disabled={!s.enabled}>
              {i + 1}. {flowStepTitle(s)}
              {s.id === self ? " (again)" : ""}
              {s.enabled ? "" : " (off)"}
            </option>
          ))}
          {value.go === "step" && !steps.some((s) => s.id === value.stepId) && <option value={encoded}>Deleted step</option>}
        </optgroup>
        <option value="end">End the run (done)</option>
        <option value="fail">Fail the run</option>
      </select>
    </label>
  );
}

function RoiFields({ roi, onChange }: { roi: FlowRoi | undefined; onChange: (roi: FlowRoi | undefined) => void }) {
  return (
    <div className="flex flex-col gap-2 rounded-xl border border-[var(--pc-line)] p-2">
      <label className="flex min-h-9 cursor-pointer items-center justify-between gap-2 text-xs text-[var(--pc-ink)]">
        Look only in an area
        <Switch checked={Boolean(roi)} aria-label="Look only in an area" onChange={() => onChange(roi ? undefined : { x: 0, y: 0.5, width: 1, height: 0.5 })} />
      </label>
      {roi && (
        <div className="grid grid-cols-2 gap-2 @md:grid-cols-4">
          {(["x", "y", "width", "height"] as const).map((key) => (
            <NumField
              key={key}
              compact
              label={key === "x" ? "Left" : key === "y" ? "Top" : key === "width" ? "Width" : "Height"}
              suffix="%"
              value={pct(roi[key])}
              min={key === "width" || key === "height" ? 1 : 0}
              max={100}
              onChange={(n) => {
                const next = { ...roi, [key]: unit(n) };
                next.width = Math.min(next.width, 1 - next.x);
                next.height = Math.min(next.height, 1 - next.y);
                onChange(next);
              }}
            />
          ))}
        </div>
      )}
    </div>
  );
}

function MatchFields({ match, name, onChange }: { match: FlowMatch; name: string; onChange: (match: FlowMatch) => void }) {
  return (
    <>
      <label className={labelClass}>
        Text
        <textarea
          value={match.texts.join("\n")}
          rows={Math.min(4, Math.max(2, match.texts.length))}
          onChange={(event) => onChange({ ...match, texts: event.target.value.split("\n").slice(0, 10).map((t) => t.slice(0, 200)) })}
          className={cn(fieldClass, "py-2")}
          placeholder="e.g. Sign in"
          data-flow-texts
        />
        <span className="text-meta leading-snug">One per line; any of them matches.</span>
      </label>
      <div className="grid gap-2 @md:grid-cols-[minmax(0,1fr)_auto]">
        <Segmented
          label="Match"
          name={`flow-match-${name}`}
          value={match.mode}
          onChange={(mode) => onChange({ ...match, mode })}
          options={[
            { id: "contains", label: "Contains", hint: "Anywhere in a line" },
            { id: "exact", label: "Exact words", hint: "Whole words only" },
            { id: "regex", label: "Regex", hint: "A regular expression" },
            { id: "fuzzy", label: "Fuzzy", hint: "Close enough: forgives 0/O and 1/l/I" },
          ]}
        />
        <label className="pc-choice-row gap-2 self-end border border-[var(--pc-line)] px-3 text-xs">
          Match case
          <Switch checked={match.caseSensitive} onChange={() => onChange({ ...match, caseSensitive: !match.caseSensitive })} aria-label="Match case" />
        </label>
      </div>
      <div className="grid grid-cols-2 gap-2">
        {match.mode === "fuzzy" && (
          <NumField compact label="Lowest similarity" suffix="%" value={pct(match.minSimilarity)} min={0} max={100} onChange={(n) => onChange({ ...match, minSimilarity: unit(n) })} />
        )}
        <NumField compact label="Lowest confidence" suffix="%" value={pct(match.minConfidence)} min={0} max={100} onChange={(n) => onChange({ ...match, minConfidence: unit(n) })} title="Only for OCR engines that report confidence; the built-in one does not" />
      </div>
    </>
  );
}

function ActionFields({ action, anchored, onChange }: { action: FlowAction; anchored: boolean; onChange: (action: FlowAction) => void }) {
  const types = (Object.keys(ACTION_LABEL) as FlowActionType[]).filter((t) => anchored || (t !== "tapMatch" && t !== "longPressMatch"));
  const pointFields = (label: string, value: { x: number; y: number }, set: (p: { x: number; y: number }) => void, min = 0) => (
    <>
      <NumField compact label={`${label} x`} suffix="%" value={pct(value.x)} min={min} max={100} onChange={(n) => set({ ...value, x: unit(n) })} />
      <NumField compact label={`${label} y`} suffix="%" value={pct(value.y)} min={min} max={100} onChange={(n) => set({ ...value, y: unit(n) })} />
    </>
  );
  const duration = (value: number, set: (n: number) => void, min: number) => <NumField compact label="Press time" suffix="ms" value={value} min={min} max={10_000} onChange={set} />;
  return (
    <div className="flex flex-col gap-2 rounded-xl border border-[var(--pc-line)] p-2">
      <label className={labelClass}>
        Then
        <select value={action.type} onChange={(event) => onChange(newAction(event.target.value as FlowActionType))} className={selectClass} data-flow-action>
          {types.map((t) => (
            <option key={t} value={t}>
              {ACTION_LABEL[t]}
            </option>
          ))}
        </select>
      </label>
      <div className="grid grid-cols-2 gap-2 @md:grid-cols-4">
        {(action.type === "tapMatch" || action.type === "longPressMatch") && pointFields("Offset", action.offset, (offset) => onChange({ ...action, offset }), -100)}
        {action.type === "longPressMatch" && duration(action.durationMs, (durationMs) => onChange({ ...action, durationMs }), 300)}
        {action.type === "tap" && pointFields("At", action.point, (point) => onChange({ ...action, point }))}
        {action.type === "tap" && duration(action.durationMs, (durationMs) => onChange({ ...action, durationMs }), 10)}
        {action.type === "swipe" && pointFields("From", action.from, (from) => onChange({ ...action, from }))}
        {action.type === "swipe" && pointFields("To", action.to, (to) => onChange({ ...action, to }))}
        {action.type === "swipe" && duration(action.durationMs, (durationMs) => onChange({ ...action, durationMs }), 50)}
        {action.type === "wait" && <NumField compact label="Wait" suffix="ms" value={action.ms} min={0} max={600_000} onChange={(ms) => onChange({ ...action, ms })} />}
      </div>
      {action.type === "text" && (
        <label className={labelClass}>
          Text to type
          <input value={action.value} maxLength={300} onChange={(event) => onChange({ ...action, value: event.target.value })} className={fieldClass} />
          <span className="text-meta leading-snug">No line breaks: press ENTER with a key step.</span>
        </label>
      )}
      {action.type === "key" && (
        <label className={labelClass}>
          Key
          <select value={action.key} onChange={(event) => onChange({ ...action, key: event.target.value })} className={selectClass}>
            {FLOW_KEYS.map((k) => (
              <option key={k} value={k}>
                {k}
              </option>
            ))}
          </select>
        </label>
      )}
      {action.type === "openApp" && (
        <div className="grid gap-2 @md:grid-cols-2">
          <label className={labelClass}>
            Package
            <input value={action.packageName} placeholder="com.example.app" onChange={(event) => onChange({ ...action, packageName: event.target.value.trim() })} className={fieldClass} />
          </label>
          <label className={labelClass}>
            Activity (optional)
            <input value={action.activity} placeholder=".MainActivity" onChange={(event) => onChange({ ...action, activity: event.target.value })} className={fieldClass} />
          </label>
          <label className="pc-choice-row gap-2 border border-[var(--pc-line)] px-3 text-xs">
            Restart the app first
            <Switch checked={action.restart} onChange={() => onChange({ ...action, restart: !action.restart })} aria-label="Restart the app first" />
          </label>
        </div>
      )}
    </div>
  );
}

function RuleFields({ step, steps, onChange }: { step: FlowStep; steps: FlowStep[]; onChange: (rules: FlowRule[]) => void }) {
  const rules = step.rules ?? [];
  const set = (at: number, change: Partial<FlowRule>) => onChange(rules.map((r, i) => (i === at ? { ...r, ...change } : r)));
  return (
    <div className="flex flex-col gap-2">
      <p className="text-meta text-[var(--pc-muted)]">Each look tries the rules in order; the first text found decides where to go.</p>
      {rules.map((rule, i) => (
        <fieldset key={i} className="flex flex-col gap-2 rounded-xl border border-[var(--pc-line)] p-2" data-flow-rule={i + 1}>
          <legend className="px-1 text-meta font-semibold text-[var(--pc-ink)]">Rule {i + 1}</legend>
          <MatchFields match={rule.match} name={`${step.id}-${i}`} onChange={(match) => set(i, { match })} />
          <RoiFields roi={rule.roi} onChange={(roi) => onChange(rules.map((r, k) => (k !== i ? r : roi ? { ...r, roi } : { label: r.label, match: r.match, then: r.then })))} />
          <TransitionField label="If shown" value={rule.then} steps={steps} self={step.id} onChange={(then) => set(i, { then })} />
          {rules.length > 1 && (
            <GhostButton onClick={() => onChange(rules.filter((_, k) => k !== i))} className="self-start">
              <Trash2 className="size-3.5" aria-hidden /> Remove rule
            </GhostButton>
          )}
        </fieldset>
      ))}
      {rules.length < 10 && (
        <GhostButton onClick={() => onChange([...rules, { label: "", match: newMatch(), then: { go: "next" } }])} className="self-start">
          Add rule
        </GhostButton>
      )}
    </div>
  );
}

function Issues({ issues }: { issues: FlowIssue[] }) {
  if (issues.length === 0) return null;
  return (
    <ul className="flex flex-col gap-1" data-flow-issues>
      {issues.map((issue, i) => (
        <li key={i} className={cn("rounded-lg px-2 py-1.5 text-xs", issue.level === "error" ? "bg-[var(--pc-warn-soft)] text-[var(--pc-warn)]" : "bg-[var(--pc-accent-soft)] text-[var(--pc-ink)]")}>
          {issue.message}
          <span className="ml-1 font-mono text-meta opacity-70">{issue.field}</span>
        </li>
      ))}
    </ul>
  );
}

function StepEditor({ step, steps, issues, onChange }: { step: FlowStep; steps: FlowStep[]; issues: FlowIssue[]; onChange: (step: FlowStep) => void }) {
  const patch = (change: Partial<FlowStep>) => onChange({ ...step, ...change });
  const reads = step.kind !== "action";
  return (
    <div className="flex flex-col gap-3 border-t border-[var(--pc-line)] p-2" data-flow-editor>
      <Issues issues={issues} />
      <div className="grid gap-2 @md:grid-cols-2">
        <label className={labelClass}>
          Name
          <input value={step.label} maxLength={80} placeholder={flowStepTitle({ ...step, label: "" })} onChange={(event) => patch({ label: event.target.value })} className={fieldClass} data-flow-label />
        </label>
        <label className={labelClass}>
          Kind
          <select value={step.kind} onChange={(event) => onChange(changeKind(step, event.target.value as FlowStepKind))} className={selectClass} data-flow-kind>
            {KIND_OPTIONS.map((o) => (
              <option key={o.id} value={o.id}>
                {o.label}
              </option>
            ))}
          </select>
        </label>
      </div>
      {(step.kind === "act" || step.kind === "assert") && (
        <>
          <MatchFields match={step.match ?? newMatch()} name={step.id} onChange={(match) => patch({ match })} />
          <RoiFields roi={step.roi} onChange={(roi) => (roi ? patch({ roi }) : onChange((({ roi: _drop, ...rest }) => (void _drop, rest))(step)))} />
        </>
      )}
      {step.kind === "assert" && (
        <Segmented
          label="Passes when the text"
          name={`flow-expect-${step.id}`}
          value={step.expect ?? "present"}
          onChange={(expect) => patch({ expect })}
          options={[
            { id: "present", label: "Is shown" },
            { id: "absent", label: "Is gone" },
          ]}
        />
      )}
      {step.kind === "act" && <ActionFields action={step.action ?? { type: "none" }} anchored onChange={(action) => patch({ action })} />}
      {step.kind === "action" && <ActionFields action={step.action ?? { type: "key", key: "BACK" }} anchored={false} onChange={(action) => patch({ action })} />}
      {step.kind === "branch" && <RuleFields step={step} steps={steps} onChange={(rules) => patch({ rules })} />}
      <div className="grid grid-cols-2 gap-2 @md:grid-cols-3">
        {reads && (
          <>
            <NumField compact label="Keep looking for" suffix="ms" value={step.timeoutMs} min={0} max={600_000} onChange={(timeoutMs) => patch({ timeoutMs })} title="0 looks once" />
            <NumField compact label="Look every" suffix="ms" value={step.pollMs} min={250} max={60_000} onChange={(pollMs) => patch({ pollMs })} />
            <NumField compact label="Retries" value={step.retries} min={0} max={20} onChange={(retries) => patch({ retries })} />
            <NumField compact label="Wait before retry" suffix="ms" value={step.backoffMs} min={0} max={60_000} onChange={(backoffMs) => patch({ backoffMs })} title="Doubled before each further retry" />
          </>
        )}
        <NumField compact label="Then wait" suffix="ms" value={step.delayMs} min={0} max={3_600_000} onChange={(delayMs) => patch({ delayMs })} />
      </div>
      <div className="grid gap-2 @md:grid-cols-3">
        {step.kind !== "branch" && <TransitionField label="When it succeeds" value={step.onSuccess} steps={steps} self={step.id} onChange={(onSuccess) => patch({ onSuccess })} />}
        {reads && <TransitionField label="When it times out" value={step.onTimeout} steps={steps} self={step.id} onChange={(onTimeout) => patch({ onTimeout })} />}
        <TransitionField label="On an error" value={step.onError} steps={steps} self={step.id} onChange={(onError) => patch({ onError })} />
      </div>
    </div>
  );
}

/** The flow's steps, limits, checks, and saving. */
export function FlowSteps({
  tab,
  device,
  selectedStepId,
  onSelect,
}: {
  tab: MacroTab;
  /** The phone "Test step" plays on: the one shown. */
  device: Device | null;
  selectedStepId: string | null;
  onSelect: (id: string | null) => void;
}) {
  useRunVersion();
  const draft = useFlowDraft(tab);
  const issues = useFlowIssues(draft.flow);
  const canTest = device?.status === "online" && !phoneRun(device.id)?.live;
  const fileRef = useRef<HTMLInputElement>(null);
  const [fileError, setFileError] = useState<string | null>(null);
  const flow = draft.flow;
  const steps = flow.steps;
  // An empty flow's "add a step" is what the empty box already says.
  const errors = steps.length ? issues.filter((i) => i.level === "error").length : 0;
  const general = steps.length ? issues.filter((i) => !i.stepId || !steps.some((s) => s.id === i.stepId)) : [];

  const duplicate = (id: string) => {
    const copy = duplicateStep(flow, id);
    draft.edit(() => copy.flow);
    onSelect(copy.id);
  };

  const add = (kind: FlowStepKind) => {
    const step = newFlowStep(kind);
    draft.edit((f) => insertStep(f, step, selectedStepId));
    onSelect(step.id);
  };

  return (
    <Card title={`Flow steps (${steps.length})`} className="@container" data-flow-steps>
      {draft.dirty && (
        <div className="flex flex-wrap items-center gap-2 rounded-xl bg-[var(--pc-warn-soft)] px-3 py-2 text-xs text-[var(--pc-ink)]" data-flow-unsaved>
          <span className="min-w-0 flex-1">Unsaved changes. Runs from the header use the saved version.</span>
          <button type="button" onClick={draft.save} className="inline-flex min-h-11 items-center rounded-lg bg-[var(--pc-accent-fill)] px-3 text-sm font-semibold text-white" data-flow-save>
            Save
          </button>
          <GhostButton onClick={draft.discard} data-flow-discard>
            Discard
          </GhostButton>
        </div>
      )}
      {errors > 0 && (
        <p role="status" className="text-xs text-[var(--pc-warn)]" data-flow-error-count>
          {errors} error{errors === 1 ? "" : "s"}: runs are refused until {errors === 1 ? "it is" : "they are"} fixed.
        </p>
      )}
      <Issues issues={general} />

      <div className="grid grid-cols-3 gap-2">
        <NumField compact label="Most steps" value={flow.limits.maxSteps} min={1} max={10_000} onChange={(maxSteps) => draft.edit((f) => ({ ...f, limits: { ...f.limits, maxSteps } }))} />
        <NumField
          compact
          label="Longest run"
          suffix="s"
          value={Math.round(flow.limits.maxRuntimeMs / 1000)}
          min={1}
          max={86_400}
          onChange={(s) => draft.edit((f) => ({ ...f, limits: { ...f.limits, maxRuntimeMs: s * 1000 } }))}
        />
        <NumField
          compact
          label="Oldest screenshot"
          suffix="ms"
          value={flow.limits.maxFrameAgeMs}
          min={500}
          max={60_000}
          onChange={(maxFrameAgeMs) => draft.edit((f) => ({ ...f, limits: { ...f.limits, maxFrameAgeMs } }))}
          title="An action never rests on a screenshot older than this"
        />
      </div>

      <div className="flex flex-wrap gap-1.5" data-flow-add>
        {(
          [
            ["act", "Wait & tap text", <ScanText key="i" className="size-3.5" aria-hidden />],
            ["assert", "Check text", <ScanText key="i" className="size-3.5" aria-hidden />],
            ["branch", "Branch", <GitBranch key="i" className="size-3.5" aria-hidden />],
            ["action", "Action", <Zap key="i" className="size-3.5" aria-hidden />],
          ] as const
        ).map(([kind, label, icon]) => (
          <GhostButton key={kind} disabled={steps.length >= MAX_FLOW_STEPS} onClick={() => add(kind)} data-flow-add-step={kind}>
            {icon}
            {label}
          </GhostButton>
        ))}
      </div>

      {steps.length === 0 ? (
        <p className="rounded-xl border border-dashed border-[var(--pc-line)] p-4 text-center text-xs text-[var(--pc-muted)]">
          <MousePointerClick className="mx-auto mb-1 size-4" aria-hidden />
          No steps yet. Press Record and click the screen, or add one above.
        </p>
      ) : (
        <ol className="flex flex-col gap-1.5">
          {steps.map((step, index) => {
            const selected = step.id === selectedStepId;
            const own = issues.filter((i) => i.stepId === step.id);
            const bad = own.some((i) => i.level === "error");
            return (
              <li key={step.id} data-flow-step={index + 1} className={cn("rounded-xl border bg-[var(--pc-paper)]", selected ? "border-[var(--pc-accent)]" : "border-[var(--pc-line)]", !step.enabled && "opacity-60")}>
                <div className="flex items-center gap-1 p-1">
                  <label className="flex size-11 shrink-0 cursor-pointer items-center justify-center" title={step.enabled ? "Skip this step" : "Play this step"}>
                    <Checkbox aria-label={`Step ${index + 1} enabled`} checked={step.enabled} onChange={() => draft.edit((f) => patchStep(f, step.id, { enabled: !step.enabled }))} />
                  </label>
                  <button type="button" aria-expanded={selected} onClick={() => onSelect(selected ? null : step.id)} className="flex min-h-11 min-w-0 flex-1 items-center gap-2 rounded-lg px-1 text-left">
                    <span className="flex size-6 shrink-0 items-center justify-center rounded-full text-meta font-semibold text-[#071016]" style={{ backgroundColor: stepColor(index) }}>
                      {index + 1}
                    </span>
                    <span className="flex min-w-0 flex-col">
                      <span className="flex items-center gap-1.5 text-xs font-medium text-[var(--pc-ink)]">
                        {flowStepTitle(step)}
                        {bad && <span className="rounded bg-[var(--pc-warn-soft)] px-1 text-meta text-[var(--pc-warn)]">error</span>}
                      </span>
                      <span className="truncate font-mono text-meta text-[var(--pc-muted)]">{flowStepSummary(step, steps)}</span>
                    </span>
                  </button>
                  <IconButton label={`Test step ${index + 1}`} disabled={!canTest} onClick={() => device && void startPhone(device, { ...tab, flow }, step.id)} tone="accent">
                    <Play className="size-4" aria-hidden />
                  </IconButton>
                  <div className="hidden items-center sm:flex">
                    <IconButton label={`Move step ${index + 1} up`} disabled={index === 0} onClick={() => draft.edit((f) => moveStep(f, step.id, -1))}>
                      <ArrowUp className="size-4" aria-hidden />
                    </IconButton>
                    <IconButton label={`Move step ${index + 1} down`} disabled={index === steps.length - 1} onClick={() => draft.edit((f) => moveStep(f, step.id, 1))}>
                      <ArrowDown className="size-4" aria-hidden />
                    </IconButton>
                    <IconButton label={`Duplicate step ${index + 1}`} disabled={steps.length >= MAX_FLOW_STEPS} onClick={() => duplicate(step.id)}>
                      <Copy className="size-4" aria-hidden />
                    </IconButton>
                  </div>
                  <IconButton
                    label={`Delete step ${index + 1}`}
                    tone="danger"
                    onClick={() => {
                      draft.edit((f) => ({ ...f, steps: f.steps.filter((s) => s.id !== step.id) }));
                      if (selected) onSelect(null);
                    }}
                  >
                    <Trash2 className="size-4" aria-hidden />
                  </IconButton>
                </div>
                {selected && (
                  <>
                    <div className="flex flex-wrap gap-1.5 border-t border-[var(--pc-line)] p-2 sm:hidden">
                      <GhostButton disabled={index === 0} onClick={() => draft.edit((f) => moveStep(f, step.id, -1))}>
                        <ArrowUp className="size-3.5" aria-hidden /> Move up
                      </GhostButton>
                      <GhostButton disabled={index === steps.length - 1} onClick={() => draft.edit((f) => moveStep(f, step.id, 1))}>
                        <ArrowDown className="size-3.5" aria-hidden /> Move down
                      </GhostButton>
                      <GhostButton disabled={steps.length >= MAX_FLOW_STEPS} onClick={() => duplicate(step.id)}>
                        <Copy className="size-3.5" aria-hidden /> Duplicate
                      </GhostButton>
                    </div>
                    <StepEditor step={step} steps={steps} issues={own} onChange={(next) => draft.edit((f) => ({ ...f, steps: f.steps.map((s) => (s.id === step.id ? next : s)) }))} />
                  </>
                )}
              </li>
            );
          })}
        </ol>
      )}

      <div className="flex flex-wrap gap-1.5">
        <GhostButton
          onClick={() => void saveTextFile(`${JSON.stringify(flow, null, 2)}\n`, `${safeFileStem(tab.name, "flow")}.flow.json`)}
          data-flow-export
        >
          <Download className="size-3.5" aria-hidden /> Export flow JSON
        </GhostButton>
        <GhostButton onClick={() => fileRef.current?.click()} data-flow-import>
          <Upload className="size-3.5" aria-hidden /> Import flow JSON
        </GhostButton>
        <input
          ref={fileRef}
          type="file"
          accept=".json,application/json"
          className="sr-only"
          aria-label="Flow JSON file"
          data-flow-file
          onChange={(event) => {
            const file = event.target.files?.[0];
            event.target.value = "";
            if (!file) return;
            void file.text().then((text) => {
              try {
                const imported = flowFromJson(text);
                draft.edit((f) => ({ ...imported, revision: f.revision }));
                onSelect(null);
                setFileError(null);
              } catch (error) {
                setFileError(error instanceof Error ? error.message : "Could not read that file");
              }
            });
          }}
        />
      </div>
      {fileError && (
        <p role="alert" className="rounded-lg bg-[var(--pc-warn-soft)] px-2 py-1.5 text-xs text-[var(--pc-warn)]">
          {fileError}
        </p>
      )}
    </Card>
  );
}

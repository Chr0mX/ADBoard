"use client";

import { useRef, useState } from "react";
import { ArrowDown, ArrowUp, Copy, Download, GitBranch, MousePointerClick, Play, ScanSearch, Trash2, Upload, Zap } from "lucide-react";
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
  changeFind,
  changeKind,
  changeStepFind,
  cleanVariable,
  duplicateStep,
  flowFromJson,
  flowStepSummary,
  flowStepTitle,
  insertStep,
  lookOf,
  moveStep,
  newFlowStep,
  newMatch,
  newNode,
  patchStep,
  savedNames,
  templateSrc,
  withLook,
} from "@/lib/macro/flow-core";
import type { FlowAction, FlowActionType, FlowFind, FlowIssue, FlowLook, FlowMatch, FlowNode, FlowRoi, FlowRule, FlowStep, FlowStepKind, FlowTemplate, FlowTransition } from "@/lib/macro/flow-types";
import { useOcrStatus } from "@/lib/macro/ocr";
import { cn } from "@/lib/utils";
import { Card, GhostButton, IconButton, NumField, Segmented, stepColor } from "@/components/adboard/macros/fields";
import { fieldClass } from "@/components/adboard/macros/text-step";
import { ScreenshotFields } from "@/components/adboard/macros/screenshot-fields";
import { newScreenshot } from "@/lib/macro/screenshot";
import { useFlowDraft, useFlowIssues } from "@/components/adboard/macros/flow-draft";

const selectClass = cn(fieldClass, "h-11 bg-[var(--pc-paper)]");
const labelClass = "flex min-w-0 flex-col gap-1 text-xs text-[var(--pc-muted)]";

const pct = (v: number) => Math.round(v * 100);
const unit = (n: number) => n / 100;

const KIND_OPTIONS: Array<{ id: FlowStepKind; label: string }> = [
  { id: "act", label: "Wait for something, then act" },
  { id: "assert", label: "Check the screen (confirm it worked)" },
  { id: "action", label: "Act without reading" },
  { id: "branch", label: "Branch on what is shown" },
];

const ACTION_LABEL: Record<FlowActionType, string> = {
  tapMatch: "Tap it",
  longPressMatch: "Long press it",
  saveText: "Save its text as a value",
  tap: "Tap a spot",
  swipe: "Swipe",
  text: "Type text",
  key: "Press a key",
  openApp: "Open an app",
  wait: "Wait",
  screenshot: "Save a screenshot",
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
    case "saveText":
      return { type, variable: "text" };
    case "screenshot":
      return newScreenshot();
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

/** "{coins} and {level} fill in saved values", or how to get one. */
function savedHint(saved: string[]) {
  return saved.length ? `${saved.slice(0, 4).map((n) => `{${n}}`).join(", ")} fill${saved.length === 1 ? "s" : ""} in what an earlier step saved.` : "{name} fills in a value an earlier step saved.";
}

function MatchFields({ match, name, saved, label = "Text", onChange }: { match: FlowMatch; name: string; saved: string[]; label?: string; onChange: (match: FlowMatch) => void }) {
  const status = useOcrStatus();
  const noConfidence = status?.confidence === false;
  return (
    <>
      <label className={labelClass}>
        {label}
        <textarea
          value={match.texts.join("\n")}
          rows={Math.min(4, Math.max(2, match.texts.length))}
          onChange={(event) => onChange({ ...match, texts: event.target.value.split("\n").slice(0, 10).map((t) => t.slice(0, 200)) })}
          className={cn(fieldClass, "py-2")}
          placeholder="e.g. Sign in"
          data-flow-texts
        />
        <span className="text-meta leading-snug">One per line; any of them matches. {savedHint(saved)}</span>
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
        <NumField
          compact
          label="Lowest confidence"
          suffix="%"
          value={pct(match.minConfidence)}
          min={0}
          max={100}
          disabled={noConfidence}
          onChange={(n) => onChange({ ...match, minConfidence: unit(n) })}
          title={noConfidence ? undefined : "How sure the text engine has to be of the line"}
          data-flow-confidence
        />
      </div>
      {noConfidence && (
        <p className="text-meta leading-snug text-[var(--pc-muted)]" data-flow-no-confidence>
          The text engine in use does not say how sure it is, so Lowest confidence does nothing. PaddleOCR does: Settings, Text reading.
        </p>
      )}
    </>
  );
}

function PictureFields({ template, onChange }: { template: FlowTemplate | undefined; onChange: (template: FlowTemplate) => void }) {
  if (!template) {
    return (
      <p className="rounded-xl border border-dashed border-[var(--pc-line)] p-3 text-xs text-[var(--pc-muted)]" data-flow-picture="none">
        No picture yet. Press Record, choose Picture, then click the icon on the screen or drag around it.
      </p>
    );
  }
  return (
    <div className="flex flex-wrap items-start gap-3" data-flow-picture="set">
      <div className="flex h-24 w-28 shrink-0 items-center justify-center overflow-hidden rounded-lg border border-[var(--pc-line)] bg-[var(--pc-paper)] p-1">
        {/* A data URL from the macro itself: nothing for next/image to optimize. */}
        {/* eslint-disable-next-line @next/next/no-img-element */}
        <img src={templateSrc(template)} alt="The picture to look for" className="max-h-full max-w-full object-contain" />
      </div>
      <div className="flex min-w-0 flex-1 basis-48 flex-col gap-2">
        <div className="grid grid-cols-2 gap-2">
          <NumField compact label="Lowest likeness" suffix="%" value={pct(template.minSimilarity)} min={50} max={100} onChange={(n) => onChange({ ...template, minSimilarity: unit(n) })} />
          <NumField compact label="Size may differ" suffix="%" value={pct(template.scaleTolerance)} min={0} max={50} onChange={(n) => onChange({ ...template, scaleTolerance: unit(n) })} />
        </div>
        <p className="text-meta leading-snug text-[var(--pc-muted)]">
          Cut from a {template.screenWidth}×{template.screenHeight} screen; on another size it is looked for larger or smaller to match. A smaller area to look in is faster.
        </p>
      </div>
    </div>
  );
}

function NodeFields({ node, name, onChange }: { node: FlowNode; name: string; onChange: (node: FlowNode) => void }) {
  const input = (label: string, key: "text" | "contentDesc" | "resourceId", placeholder: string) => (
    <label className={labelClass}>
      {label}
      <input value={node[key]} maxLength={200} placeholder={placeholder} spellCheck={false} onChange={(event) => onChange({ ...node, [key]: event.target.value })} className={fieldClass} data-flow-node={key} />
    </label>
  );
  return (
    <div className="flex flex-col gap-2" data-flow-element>
      <div className="grid gap-2 @md:grid-cols-3">
        {input("Id", "resourceId", "e.g. play_button")}
        {input("Text", "text", "e.g. Play")}
        {input("Description", "contentDesc", "e.g. Navigate up")}
      </div>
      <p className="text-meta leading-snug text-[var(--pc-muted)]">
        Everything filled in has to fit. Record with App element to fill these from the screen. Android phones only; games often draw their own buttons and list none.
      </p>
      <div className="grid gap-2 @md:grid-cols-[minmax(0,1fr)_auto]">
        <Segmented
          label="Match its text and description"
          name={`flow-node-${name}`}
          value={node.mode}
          onChange={(mode) => onChange({ ...node, mode })}
          options={[
            { id: "exact", label: "Exact", hint: "The whole text" },
            { id: "contains", label: "Contains", hint: "Anywhere in it" },
            { id: "regex", label: "Regex", hint: "A regular expression; saving keeps its first group" },
          ]}
        />
        <label className="pc-choice-row gap-2 self-end border border-[var(--pc-line)] px-3 text-xs">
          Match case
          <Switch checked={node.caseSensitive} onChange={() => onChange({ ...node, caseSensitive: !node.caseSensitive })} aria-label="Match case" />
        </label>
      </div>
    </div>
  );
}

/** What a step or a rule looks for, and where. `onFind` changes the way of looking. */
function LookFields({ look, name, saved, onFind, onChange }: { look: FlowLook; name: string; saved: string[]; onFind: (find: FlowFind) => void; onChange: (look: FlowLook) => void }) {
  const find = look.find ?? "ocr";
  const set = (change: FlowLook) => onChange({ ...lookOf(look), ...change });
  return (
    <>
      <Segmented
        label="Find it by"
        name={`flow-find-${name}`}
        value={find}
        onChange={onFind}
        options={[
          { id: "ocr", label: "Text", hint: "Read from the picture of the screen" },
          { id: "templateMatch", label: "Picture", hint: "An icon or button that has no text" },
          { id: "uiNode", label: "App element", hint: "What the Android app itself says is on the screen" },
        ]}
      />
      {find === "ocr" && <MatchFields match={look.match ?? newMatch()} name={name} saved={saved} onChange={(match) => set({ match })} />}
      {find === "templateMatch" && <PictureFields template={look.template} onChange={(template) => set({ template })} />}
      {find === "uiNode" && (
        <>
          <NodeFields node={look.node ?? newNode()} name={name} onChange={(node) => set({ node })} />
          <div className="flex flex-col gap-2 rounded-xl border border-[var(--pc-line)] p-2">
            <label className="flex min-h-9 cursor-pointer items-center justify-between gap-2 text-xs text-[var(--pc-ink)]">
              When it is not there, read the screen for text
              <Switch
                checked={Boolean(look.match)}
                aria-label="When it is not there, read the screen for text"
                onChange={() => set({ match: look.match ? undefined : newMatch([look.node?.text || look.node?.contentDesc || ""]) })}
                data-flow-fallback
              />
            </label>
            {look.match && <MatchFields match={look.match} name={`${name}-text`} label="Text to read instead" saved={saved} onChange={(match) => set({ match })} />}
          </div>
        </>
      )}
      <RoiFields roi={look.roi} onChange={(roi) => set({ roi })} />
    </>
  );
}

/** Where a step is: its phone and names are what a screenshot is called after. */
interface StepPlace {
  device: Device | null;
  macroName: string;
  stepName: string;
}

function ActionFields({ action, anchored, canSave = false, saved, place, onChange }: { action: FlowAction; anchored: boolean; canSave?: boolean; saved: string[]; place: StepPlace; onChange: (action: FlowAction) => void }) {
  const types = (Object.keys(ACTION_LABEL) as FlowActionType[]).filter((t) => (t === "saveText" ? canSave : anchored || (t !== "tapMatch" && t !== "longPressMatch")));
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
          <input value={action.value} maxLength={300} onChange={(event) => onChange({ ...action, value: event.target.value })} className={fieldClass} data-flow-type-text />
          <span className="text-meta leading-snug">{savedHint(saved)} No line breaks: press ENTER with a key step.</span>
        </label>
      )}
      {action.type === "saveText" && (
        <label className={labelClass}>
          Save as
          <input value={action.variable} maxLength={32} placeholder="coins" spellCheck={false} onChange={(event) => onChange({ ...action, variable: cleanVariable(event.target.value) })} className={fieldClass} data-flow-variable />
          <span className="text-meta leading-snug">
            Later steps use it as {`{${action.variable || "name"}}`} in what they look for and type. A Regex saves its first group, e.g. (\d+) coins; with no text to look for, everything in the area is saved.
          </span>
        </label>
      )}
      {action.type === "screenshot" && <ScreenshotFields action={action} saved={saved} looks={anchored} {...place} onChange={onChange} />}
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

function RuleFields({ step, steps, saved, onChange }: { step: FlowStep; steps: FlowStep[]; saved: string[]; onChange: (rules: FlowRule[]) => void }) {
  const rules = step.rules ?? [];
  const set = (at: number, rule: FlowRule) => onChange(rules.map((r, i) => (i === at ? rule : r)));
  return (
    <div className="flex flex-col gap-2">
      <p className="text-meta text-[var(--pc-muted)]">Each look tries the rules in order; the first one found decides where to go.</p>
      {rules.map((rule, i) => (
        <fieldset key={i} className="flex flex-col gap-2 rounded-xl border border-[var(--pc-line)] p-2" data-flow-rule={i + 1}>
          <legend className="px-1 text-meta font-semibold text-[var(--pc-ink)]">Rule {i + 1}</legend>
          <LookFields look={rule} name={`${step.id}-${i}`} saved={saved} onFind={(find) => set(i, withLook(rule, changeFind(rule, find)))} onChange={(look) => set(i, withLook(rule, look))} />
          <TransitionField label="If shown" value={rule.then} steps={steps} self={step.id} onChange={(then) => set(i, { ...rule, then })} />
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

function StepEditor({ step, steps, saved, issues, device, macroName, onChange }: { step: FlowStep; steps: FlowStep[]; saved: string[]; issues: FlowIssue[]; device: Device | null; macroName: string; onChange: (step: FlowStep) => void }) {
  const patch = (change: Partial<FlowStep>) => onChange({ ...step, ...change });
  const reads = step.kind !== "action";
  const number = steps.filter((s) => s.enabled || s.id === step.id).findIndex((s) => s.id === step.id) + 1;
  const place: StepPlace = { device, macroName, stepName: step.label.trim() || `step ${number}` };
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
        <LookFields look={step} name={step.id} saved={saved} onFind={(find) => onChange(changeStepFind(step, find))} onChange={(look) => onChange(withLook(step, look))} />
      )}
      {step.kind === "assert" && (
        <Segmented
          label="Passes when it"
          name={`flow-expect-${step.id}`}
          value={step.expect ?? "present"}
          onChange={(expect) => patch({ expect })}
          options={[
            { id: "present", label: "Is shown" },
            { id: "absent", label: "Is gone" },
          ]}
        />
      )}
      {step.kind === "act" && <ActionFields action={step.action ?? { type: "none" }} anchored canSave={step.find !== "templateMatch"} saved={saved} place={place} onChange={(action) => patch({ action })} />}
      {step.kind === "action" && <ActionFields action={step.action ?? { type: "key", key: "BACK" }} anchored={false} saved={saved} place={place} onChange={(action) => patch({ action })} />}
      {step.kind === "branch" && <RuleFields step={step} steps={steps} saved={saved} onChange={(rules) => patch({ rules })} />}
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
  const saved = savedNames(flow);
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
            ["act", "Wait & tap", <ScanSearch key="i" className="size-3.5" aria-hidden />],
            ["assert", "Check", <ScanSearch key="i" className="size-3.5" aria-hidden />],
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
                    <StepEditor step={step} steps={steps} saved={saved} issues={own} device={device} macroName={tab.name} onChange={(next) => draft.edit((f) => ({ ...f, steps: f.steps.map((s) => (s.id === step.id ? next : s)) }))} />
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

"use client";

import { useRef, useState } from "react";
import { OctagonX, Play, RefreshCw, ScanSearch } from "lucide-react";
import { Switch } from "@/components/ui/switch";
import { macroDevicesClient } from "@/lib/api/client";
import type { MacroTab } from "@/lib/macro/core";
import {
  areaForLine,
  areaForPicture,
  boxAround,
  changeStepFind,
  classifyGesture,
  elementLabel,
  elementsAt,
  flowStepTitle,
  insertStep,
  lineAt,
  lookOf,
  newMatch,
  nodeFor,
  pictureAround,
  rectBetween,
  screenPoint,
  stepForFound,
  stepFromGesture,
  takeLook,
  templateSrc,
  type AppElement,
  type Gesture,
  type ReadLine,
} from "@/lib/macro/flow-core";
import type { FlowEvent, FlowFind, FlowLook, FlowPoint, FlowRoi, FlowStep } from "@/lib/macro/flow-types";
import { cutPicture, previewSnapshot, takeSnapshot, useFlowEvents, type Snapshot } from "@/lib/macro/flow";
import { emergencyStop, liveRunCount, phoneRun, phoneStartError, startPhone, useRunVersion } from "@/lib/macro/runs";
import type { Device } from "@/lib/devices/types";
import { cn } from "@/lib/utils";
import { GhostButton, Segmented } from "@/components/adboard/macros/fields";
import { LivePreview, MacroPreview } from "@/components/adboard/macros/preview";
import { fieldClass } from "@/components/adboard/macros/text-step";
import { DiscordBadge } from "@/components/adboard/screenshot-result";
import { useFlowDraft } from "@/components/adboard/macros/flow-draft";

/** What a recording picked up, waiting to be added. */
interface Pending {
  /** Set for a click or swipe; an area pick has none. */
  gesture: Gesture | null;
  /** The step a gesture becomes. */
  step: FlowStep | null;
  /** What was picked and where to look for it; null when nothing was there. */
  look: FlowLook | null;
  /** Where it is on this screenshot. */
  box?: FlowRoi;
  /** The other texts or elements there, to pick instead. */
  lines: ReadLine[];
  line: ReadLine | null;
  elements: AppElement[];
  /** All elements of the screen: an id that is not unique needs the text too. */
  all: AppElement[];
  element: AppElement | null;
}

const NOTHING: Pending = { gesture: null, step: null, look: null, lines: [], line: null, elements: [], all: [], element: null };

/** Where a step was found on the frozen screenshot. */
interface Tried {
  text: string;
  found: Array<{ box: FlowRoi; label: string }>;
}

const MAX_ELEMENTS = 40;
/** Texts with a value a run fills in cannot be found before one runs. */
const usesValues = (look: FlowLook) => [...(look.match?.texts ?? []), look.node?.text, look.node?.contentDesc].some((t) => t && /\{[A-Za-z_]\w*\}/.test(t));

const percent = (v: number) => `${Math.round(v * 100)}%`;

const boxStyle = (box: FlowRoi) => ({ left: percent(box.x), top: percent(box.y), width: percent(box.width), height: percent(box.height) });

function Crosshair({ at }: { at: FlowPoint }) {
  return (
    <span aria-hidden data-flow-target className="absolute size-6 -translate-x-1/2 -translate-y-1/2" style={{ left: percent(at.x), top: percent(at.y) }}>
      <span className="absolute left-1/2 top-0 h-full w-0.5 -translate-x-1/2 bg-[var(--pc-warn)]" />
      <span className="absolute left-0 top-1/2 h-0.5 w-full -translate-y-1/2 bg-[var(--pc-warn)]" />
      <span className="absolute inset-1 rounded-full border-2 border-[var(--pc-warn)]" />
    </span>
  );
}

/** The area read, the text matched and where the action goes. */
function Marks({ roi, box, target, targetTo, label }: { roi?: FlowRoi; box?: FlowRoi; target?: FlowPoint; targetTo?: FlowPoint; label?: string }) {
  return (
    <>
      {roi && <div aria-hidden data-flow-roi className="absolute rounded-md border-2 border-dashed border-[var(--pc-accent)]" style={boxStyle(roi)} />}
      {box && (
        <div aria-hidden data-flow-box className="absolute rounded-sm border-2 border-[var(--pc-signal)] bg-[var(--pc-signal)]/20" style={boxStyle(box)}>
          {label && <span className="absolute -top-4 left-0 whitespace-nowrap rounded bg-[var(--pc-signal)] px-1 text-meta font-semibold text-[var(--pc-on-signal)]">{label}</span>}
        </div>
      )}
      {target && targetTo && (
        <svg aria-hidden className="absolute inset-0 size-full" viewBox="0 0 1 1" preserveAspectRatio="none">
          <line x1={target.x} y1={target.y} x2={targetTo.x} y2={targetTo.y} stroke="var(--pc-warn)" strokeWidth={2} vectorEffect="non-scaling-stroke" />
        </svg>
      )}
      {target && <Crosshair at={target} />}
      {targetTo && <Crosshair at={targetTo} />}
    </>
  );
}

/** Only reading text has a confidence: a picture or an element has a likeness, or simply is there. */
const scoreOf = (e: { similarity?: number; confidence?: number | null }, find: FlowFind = "ocr") => {
  if (e.similarity === undefined) return "";
  const sure = e.confidence === undefined || e.confidence === null ? (find === "ocr" ? " · confidence not reported" : "") : ` · confidence ${percent(e.confidence)}`;
  return `similarity ${percent(e.similarity)}${sure}`;
};

/** One line of the trace. */
function describe(event: FlowEvent): string {
  const at = event.stepNumber ? `${event.stepNumber} · ` : "";
  switch (event.state) {
    case "step":
      return `${at}${event.detail ?? "step"}`;
    case "looking":
      return `${at}looking…`;
    case "matched":
      return `${at}${event.matched ? `found “${event.matched}”` : (event.detail ?? "condition met")}`;
    case "saved":
      return `${at}saved ${event.detail ?? "a value"}`;
    case "action":
      return `${at}${event.dryRun ? "would " : ""}${event.action}${event.target ? ` at ${percent(event.target.x)}, ${percent(event.target.y)}` : ""}`;
    case "screenshot":
      return `${at}${event.dryRun ? "would save" : "saved"} ${event.detail ?? "a screenshot"}`;
    case "retrying":
      return `${at}retry ${event.retry}: ${event.detail ?? ""}`;
    case "finished":
      return `ended: ${event.reason}${event.detail ? ` — ${event.detail}` : ""}`;
    default:
      return `${at}${event.state}`;
  }
}

/**
 * The flow studio's screen: the phone live (or frozen while recording), what a
 * run reads and touches drawn over it, and Run / Dry run / Emergency Stop.
 */
export function FlowStage({
  tab,
  device,
  live,
  selectedStepId,
  onSelect,
  maxHeight,
}: {
  tab: MacroTab;
  /** The phone shown; null shows the reference screen. */
  device: Device | null;
  live: boolean;
  selectedStepId: string | null;
  onSelect: (id: string | null) => void;
  maxHeight?: string;
}) {
  useRunVersion();
  const draft = useFlowDraft(tab);
  const [recording, setRecording] = useState(false);
  const [mode, setMode] = useState<"gesture" | "area">("gesture");
  const [find, setFind] = useState<FlowFind>("ocr");
  const [tried, setTried] = useState<Tried | null>(null);
  const [send, setSend] = useState(true);
  const [shot, setShot] = useState<(Snapshot & { deviceId: string }) | null>(null);
  const [pending, setPending] = useState<Pending | null>(null);
  const [drag, setDrag] = useState<FlowRoi | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const press = useRef<{ id: number; at: FlowPoint; x: number; y: number; time: number; moved: number } | null>(null);
  const events = useFlowEvents(device?.id ?? null).filter((e) => e.macroId === tab.id);

  const flow = draft.flow;
  const selected = flow.steps.find((s) => s.id === selectedStepId) ?? null;
  const selectedNumber = selected ? flow.steps.indexOf(selected) + 1 : 0;
  const frozen = recording && shot && shot.deviceId === device?.id ? shot : null;
  const online = device?.status === "online";
  const anyLive = liveRunCount(tab.id) > 0;
  const run = device ? phoneRun(device.id) : null;
  const mine = run && run.tabId === tab.id ? run : null;
  const last = [...events].reverse().find((e) => e.box || e.target || e.roi) ?? mine?.flow;
  const finished = mine && !mine.live ? mine : null;
  const shown = mine?.flow;

  const fail = (e: unknown) => setError(e instanceof Error ? e.message : "That did not work");

  const freeze = async () => {
    if (!device) return;
    setBusy("Reading the screen…");
    setError(null);
    setPending(null);
    setTried(null);
    try {
      setShot({ ...(await takeSnapshot(device.id)), deviceId: device.id });
    } catch (e) {
      setShot(null);
      fail(e);
    } finally {
      setBusy(null);
    }
  };

  const toggleRecording = () => {
    const next = !recording;
    setRecording(next);
    setPending(null);
    setTried(null);
    setDrag(null);
    setError(null);
    if (next) void freeze();
    else setShot(null);
  };

  const working = async (what: string, job: () => Promise<void>) => {
    setBusy(what);
    setError(null);
    try {
      await job();
    } catch (e) {
      fail(e);
    } finally {
      setBusy(null);
    }
  };

  const withLine = (gesture: Gesture | null, line: ReadLine | null, lines: ReadLine[], roi?: FlowRoi): Pending => {
    // A click looks around its text; a dragged area is kept as it was dragged.
    const area = roi ?? (line ? areaForLine(line.box) : undefined);
    return {
      ...NOTHING,
      gesture,
      step: gesture && stepFromGesture(gesture, line),
      look: area ? { roi: area, ...(line ? { match: newMatch([line.text]) } : {}) } : null,
      box: line?.box,
      lines,
      line,
    };
  };
  const withElement = (gesture: Gesture | null, element: AppElement | null, elements: AppElement[], all: AppElement[], roi?: FlowRoi): Pending => {
    if (!element) return { ...NOTHING, gesture, step: gesture && stepFromGesture(gesture, null) };
    const look: FlowLook = { ...(roi ? { roi } : {}), find: "uiNode", node: nodeFor(element, all) };
    return { ...NOTHING, gesture, step: gesture && stepForFound(gesture, element.box, look), look, box: element.box, elements, all, element };
  };
  const withPicture = async (gesture: Gesture | null, box: FlowRoi): Promise<Pending> => {
    const look: FlowLook = { roi: areaForPicture(box), find: "templateMatch", template: await cutPicture(frozen!.snapshotId, box) };
    return { ...NOTHING, gesture, step: gesture && stepForFound(gesture, box, look), look, box };
  };

  /** What is at a click: the text, a picture of that spot, or the app's element. */
  const pick = (gesture: Gesture) => {
    if (!frozen) return;
    if (gesture.type === "swipe") {
      setPending({ ...NOTHING, gesture, step: stepFromGesture(gesture, null) });
      return;
    }
    const { at } = gesture;
    void working("Reading…", async () => {
      if (find === "templateMatch") return setPending(await withPicture(gesture, pictureAround(at, frozen.width / frozen.height)));
      if (find === "uiNode") {
        const all = (await previewSnapshot(frozen.snapshotId, { find })).nodes ?? [];
        const under = elementsAt(all, at);
        return setPending(withElement(gesture, under[0] ?? null, under, all));
      }
      // A full-width strip, so the line is not cut.
      const around = boxAround(at);
      const read = await previewSnapshot(frozen.snapshotId, { roi: { x: 0, y: around.y, width: 1, height: around.height } });
      setPending(withLine(gesture, lineAt(read.lines, at), read.lines));
    });
  };

  const pickArea = (roi: FlowRoi) => {
    if (!frozen) return;
    void working("Reading…", async () => {
      if (find === "templateMatch") return setPending(await withPicture(null, roi));
      if (find === "uiNode") {
        const all = (await previewSnapshot(frozen.snapshotId, { find })).nodes ?? [];
        const middle = (e: AppElement) => ({ x: e.box.x + e.box.width / 2, y: e.box.y + e.box.height / 2 });
        const inside = all.filter((e) => middle(e).x >= roi.x && middle(e).x <= roi.x + roi.width && middle(e).y >= roi.y && middle(e).y <= roi.y + roi.height);
        if (!inside.length) throw new Error(all.length ? "The app lists nothing in that area." : "The app lists nothing on this screen. Use Text or Picture instead.");
        return setPending(withElement(null, inside[0], inside, all, roi));
      }
      const read = await previewSnapshot(frozen.snapshotId, { roi });
      setPending(withLine(null, read.lines[0] ?? null, read.lines, roi));
    });
  };

  /** Look for the selected step on this screenshot, exactly as a run would. */
  const tryStep = (step: FlowStep) => {
    if (!frozen) return;
    setPending(null);
    setTried(null);
    const number = flow.steps.indexOf(step) + 1;
    void working("Looking…", async () => {
      const looks = step.kind === "branch" ? (step.rules ?? []).map((rule, i) => ({ look: lookOf(rule), name: `rule ${i + 1}: ` })) : [{ look: lookOf(step), name: "" }];
      const found: Tried["found"] = [];
      for (const { look, name } of looks) {
        let matches = (await previewSnapshot(frozen.snapshotId, look)).matches;
        // An element that is not there: its texts are read instead, as in a run.
        if (!matches.length && look.find === "uiNode" && look.match) matches = (await previewSnapshot(frozen.snapshotId, { roi: look.roi, match: look.match })).matches;
        found.push(...matches.slice(0, 20).map((m) => ({ box: m.box, label: `${name}${percent(m.similarity)}` })));
      }
      const places = found.length === 1 ? "1 place" : `${found.length} places`;
      const values = !found.length && looks.some((l) => usesValues(l.look)) ? " Saved values are only filled in while a run plays." : "";
      setTried({ found, text: found.length ? `Step ${number}: found in ${places}. A run uses the first.` : `Step ${number}: not found on this screenshot.${values}` });
    });
  };

  const sendGesture = async (gesture: Gesture) => {
    if (!device) return;
    const points = gesture.type === "swipe" ? [gesture.from, gesture.to] : [gesture.at];
    const durationMs = gesture.type === "tap" ? 50 : gesture.durationMs;
    await macroDevicesClient.sendGesture("selected", [device], [{ pointer: 0, startMs: 0, durationMs, points }]);
  };

  const add = async () => {
    const step = pending?.step;
    if (!step) return;
    const gesture = pending.gesture;
    draft.edit((f) => insertStep(f, step, selectedStepId));
    onSelect(step.id);
    setPending(null);
    if (!send || !gesture) return;
    setBusy("Sending to the phone…");
    try {
      await sendGesture(gesture);
      await new Promise((resolve) => setTimeout(resolve, 700));
      await freeze();
    } catch (e) {
      fail(e);
    } finally {
      setBusy(null);
    }
  };

  /** Let the selected step (or one rule of a branch) look for what was picked. */
  const applyPicked = (rule?: number) => {
    const look = pending?.look;
    if (!look || !selected) return;
    const change = (s: FlowStep): FlowStep =>
      rule === undefined ? takeLook(look.find ? changeStepFind(s, look.find) : s, look) : { ...s, rules: (s.rules ?? []).map((r, i) => (i === rule ? takeLook(r, look) : r)) };
    draft.edit((f) => ({ ...f, steps: f.steps.map((s) => (s.id === selected.id ? change(s) : s)) }));
    setPending(null);
  };

  const addForPicked = () => {
    if (!pending?.look) return;
    const step = stepForFound(null, pending.box ?? { x: 0, y: 0, width: 1, height: 1 }, pending.look);
    draft.edit((f) => insertStep(f, step, selectedStepId));
    onSelect(step.id);
    setPending(null);
  };

  /** Point the recorded step at another line, or another element, that is there. */
  const chooseLine = (line: ReadLine) => pending && setPending(withLine(pending.gesture, line, pending.lines, pending.gesture ? undefined : pending.look?.roi));
  const chooseElement = (element: AppElement) => pending && setPending(withElement(pending.gesture, element, pending.elements, pending.all, pending.look?.roi));

  const onPointerDown = (event: React.PointerEvent<HTMLDivElement>) => {
    if (!frozen || busy) return;
    const at = screenPoint(event.clientX, event.clientY, event.currentTarget.getBoundingClientRect(), frozen.width, frozen.height);
    if (!at) return;
    event.preventDefault();
    event.stopPropagation();
    event.currentTarget.setPointerCapture(event.pointerId);
    press.current = { id: event.pointerId, at, x: event.clientX, y: event.clientY, time: performance.now(), moved: 0 };
    setPending(null);
    setTried(null);
  };
  const onPointerMove = (event: React.PointerEvent<HTMLDivElement>) => {
    const p = press.current;
    if (!p || p.id !== event.pointerId || !frozen) return;
    p.moved = Math.max(p.moved, Math.hypot(event.clientX - p.x, event.clientY - p.y));
    const to = screenPoint(event.clientX, event.clientY, event.currentTarget.getBoundingClientRect(), frozen.width, frozen.height);
    if (mode === "area" && to) setDrag(rectBetween(p.at, to));
  };
  const onPointerUp = (event: React.PointerEvent<HTMLDivElement>) => {
    const p = press.current;
    press.current = null;
    setDrag(null);
    if (!p || p.id !== event.pointerId || !frozen) return;
    const rect = event.currentTarget.getBoundingClientRect();
    const to =
      screenPoint(event.clientX, event.clientY, rect, frozen.width, frozen.height) ??
      screenPoint(Math.min(rect.right, Math.max(rect.left, event.clientX)), Math.min(rect.bottom, Math.max(rect.top, event.clientY)), rect, frozen.width, frozen.height) ??
      p.at;
    if (mode === "area") {
      const roi = rectBetween(p.at, to);
      const dragged = roi.width > 0.02 && roi.height > 0.01;
      pickArea(dragged ? roi : find === "templateMatch" ? pictureAround(to, frozen.width / frozen.height) : boxAround(to));
    } else {
      pick(classifyGesture(p.at, to, performance.now() - p.time, p.moved));
    }
  };

  const pendingAt = pending?.gesture ? (pending.gesture.type === "swipe" ? pending.gesture.from : pending.gesture.at) : undefined;
  const overlay = (
    <div
      data-flow-overlay
      className={cn("absolute inset-0 z-[8]", frozen ? "cursor-crosshair touch-none" : "pointer-events-none")}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerUp}
      onPointerCancel={() => {
        press.current = null;
        setDrag(null);
      }}
    >
      {frozen ? (
        <>
          {drag && <Marks roi={drag} />}
          {pending && <Marks roi={pending.look?.roi} box={pending.box} target={pendingAt} targetTo={pending.gesture?.type === "swipe" ? pending.gesture.to : undefined} />}
          {tried?.found.map((f, i) => <Marks key={i} box={f.box} label={f.label} />)}
        </>
      ) : mine?.live && last ? (
        <Marks roi={last.roi} box={last.box} target={last.target} targetTo={last.targetTo} label={last.similarity !== undefined ? `${last.stepNumber} · ${percent(last.similarity)}` : undefined} />
      ) : finished && last ? (
        <Marks box={last.box} target={last.target} targetTo={last.targetTo} label={last.box && last.matched ? `${last.stepNumber}` : undefined} />
      ) : (
        selected?.roi && <Marks roi={selected.roi} />
      )}
    </div>
  );

  const preview = { tab, selectedStepId: null, placing: false, emptyHint: false, readOnly: true, onSelectStep: () => {}, onMoveFinger: () => {}, onPlace: () => {}, overlay, ...(maxHeight ? { maxHeight } : {}) };

  return (
    <div className="flex min-w-0 flex-col gap-2" data-flow-stage>
      <div className="flex flex-wrap items-center gap-2">
        <GhostButton aria-pressed={recording} disabled={!online} onClick={toggleRecording} data-flow-record>
          <span aria-hidden className={cn("size-2 rounded-full", recording ? "animate-pulse bg-[var(--pc-warn)]" : "bg-[var(--pc-muted)]")} />
          {recording ? "Stop recording" : "Record"}
        </GhostButton>
        {recording && (
          <>
            <label className="pc-choice-row gap-2 border border-[var(--pc-line)] px-3 text-xs">
              Send to phone
              <Switch checked={send} onChange={() => setSend(!send)} aria-label="Send to phone" data-flow-send />
            </label>
            <GhostButton disabled={Boolean(busy)} onClick={() => void freeze()} data-flow-refreeze>
              <RefreshCw className="size-3.5" aria-hidden /> New screenshot
            </GhostButton>
            {frozen && selected && selected.kind !== "action" && (
              <GhostButton disabled={Boolean(busy)} onClick={() => tryStep(selected)} title="Look for this step on the screenshot, as a run would" data-flow-try>
                <ScanSearch className="size-3.5" aria-hidden /> Find step {selectedNumber}
              </GhostButton>
            )}
          </>
        )}
      </div>
      {recording && (
        <Segmented
          label="A press on the screen"
          name={`flow-mode-${tab.id}`}
          value={mode}
          onChange={setMode}
          options={[
            { id: "gesture", label: "Records a step", hint: "Click, hold or drag as you would on the phone" },
            { id: "area", label: "Picks an area", hint: "Drag a rectangle around it" },
          ]}
        />
      )}
      {recording && (
        <Segmented
          label="Find it again by"
          name={`flow-pick-${tab.id}`}
          value={find}
          onChange={(next) => {
            setFind(next);
            setPending(null);
          }}
          options={[
            { id: "ocr", label: "Text", hint: "Read from the picture of the screen" },
            { id: "templateMatch", label: "Picture", hint: "For an icon or button that has no text" },
            { id: "uiNode", label: "App element", hint: "What the Android app itself says is there" },
          ]}
        />
      )}
      {!device && <p className="text-meta text-[var(--pc-muted)]">Pick a phone to record and run.</p>}

      {frozen ? (
        <MacroPreview
          {...preview}
          frame={{ width: frozen.width, height: frozen.height }}
          frameLabel={`${device!.name} · frozen`}
          backdrop={
            // A data URL from the agent: nothing for next/image to optimize.
            // eslint-disable-next-line @next/next/no-img-element
            <img src={frozen.image} alt={`${device!.name}'s screen`} draggable={false} className="pointer-events-none absolute inset-0 size-full object-contain" />
          }
        />
      ) : device ? (
        <LivePreview key={device.id} {...preview} device={device} live={live && !recording} />
      ) : (
        <MacroPreview {...preview} frame={null} frameLabel="Reference screen" />
      )}

      {busy && (
        <p role="status" className="text-xs text-[var(--pc-muted)]">
          {busy}
        </p>
      )}
      {(error || (device && phoneStartError(device.id))) && (
        <p role="alert" className="rounded-lg bg-[var(--pc-warn-soft)] px-2 py-1.5 text-xs text-[var(--pc-warn)]" data-flow-error>
          {error ?? phoneStartError(device!.id)}
        </p>
      )}

      {tried && frozen && (
        <p role="status" className={cn("text-xs", tried.found.length ? "text-[var(--pc-signal)]" : "text-[var(--pc-warn)]")} data-flow-tried={tried.found.length}>
          {tried.text}
        </p>
      )}

      {pending && (
        <div className="flex flex-col gap-2 rounded-xl border border-[var(--pc-accent)] p-2 text-xs text-[var(--pc-ink)]" data-flow-pending={pending.look?.find ?? "ocr"}>
          {pending.look?.template ? (
            <div className="flex items-center gap-2">
              {/* eslint-disable-next-line @next/next/no-img-element */}
              <img src={templateSrc(pending.look.template)} alt="The picture that was cut" className="max-h-20 max-w-28 rounded-md border border-[var(--pc-line)] object-contain" data-flow-pending-picture />
              <p className="min-w-0 flex-1 text-[var(--pc-muted)]">The step looks for this picture. Too much or too little of it? Choose “Picks an area” and drag around it.</p>
            </div>
          ) : pending.element ? (
            <p>
              <span className="font-medium">“{elementLabel(pending.element)}”</span>
              <span className="block truncate font-mono text-meta text-[var(--pc-muted)]">
                {[pending.look?.node?.resourceId, (pending.element.class ?? "").replace(/^.*\./, ""), pending.element.enabled ? "" : "disabled"].filter(Boolean).join(" · ")}
              </span>
            </p>
          ) : pending.line ? (
            <p>
              <span className="font-medium">“{pending.line.text}”</span>
              <span className="block font-mono text-meta text-[var(--pc-muted)]">
                similarity 100% · confidence {pending.line.confidence == null ? "not reported" : percent(pending.line.confidence)} · box x {percent(pending.line.box.x)} y {percent(pending.line.box.y)} w{" "}
                {percent(pending.line.box.width)} h {percent(pending.line.box.height)}
              </span>
            </p>
          ) : (
            <p className="text-[var(--pc-muted)]">
              {pending.gesture?.type === "swipe" ? "A swipe." : find === "uiNode" ? "The app lists nothing there. Use Text or Picture, or keep the spot." : "No text there."}
            </p>
          )}
          {pending.step?.kind === "act" && pending.step.match && (
            <label className="flex flex-col gap-1 text-[var(--pc-muted)]">
              Text to wait for
              <input
                value={pending.step.match.texts[0] ?? ""}
                maxLength={200}
                onChange={(event) => setPending({ ...pending, step: { ...pending.step!, match: { ...pending.step!.match!, texts: [event.target.value] } } })}
                className={fieldClass}
                data-flow-pending-text
              />
            </label>
          )}
          {pending.step?.action && (
            <p className="font-mono text-meta text-[var(--pc-muted)]">
              {pending.step.action.type === "tapMatch" || pending.step.action.type === "longPressMatch"
                ? `${pending.step.action.type === "tapMatch" ? "tap" : "long press"} it, offset ${percent(pending.step.action.offset.x)}, ${percent(pending.step.action.offset.y)}`
                : pending.step.action.type === "swipe"
                  ? "swipe along the drag"
                  : "tap the spot"}
            </p>
          )}
          {pending.lines.length > 1 && (
            <div className="flex max-h-28 flex-wrap gap-1 overflow-y-auto">
              {pending.lines.map((line, i) => (
                <button
                  key={`${i}-${line.text}`}
                  type="button"
                  onClick={() => chooseLine(line)}
                  aria-pressed={line === pending.line}
                  className={cn("max-w-full truncate rounded-lg border px-2 py-1 text-left text-meta", line === pending.line ? "border-[var(--pc-signal)]" : "border-[var(--pc-line)] text-[var(--pc-muted)]")}
                >
                  {line.text}
                </button>
              ))}
            </div>
          )}
          {pending.elements.length > 1 && (
            <div className="flex max-h-28 flex-wrap gap-1 overflow-y-auto" data-flow-elements={pending.elements.length}>
              {pending.elements.slice(0, MAX_ELEMENTS).map((element, i) => (
                <button
                  key={i}
                  type="button"
                  onClick={() => chooseElement(element)}
                  aria-pressed={element === pending.element}
                  className={cn("max-w-full truncate rounded-lg border px-2 py-1 text-left text-meta", element === pending.element ? "border-[var(--pc-signal)]" : "border-[var(--pc-line)] text-[var(--pc-muted)]")}
                >
                  {elementLabel(element)}
                </button>
              ))}
            </div>
          )}
          <div className="flex flex-wrap gap-1.5">
            {pending.gesture ? (
              <GhostButton onClick={() => void add()} data-flow-add-recorded>
                {send ? "Add step and send" : "Add step"}
              </GhostButton>
            ) : (
              <>
                {selected && (selected.kind === "act" || selected.kind === "assert") && (
                  <GhostButton onClick={() => applyPicked()} data-flow-use-area>
                    Use for step {selectedNumber}
                  </GhostButton>
                )}
                {selected?.kind === "branch" &&
                  (selected.rules ?? []).map((_, i) => (
                    <GhostButton key={i} onClick={() => applyPicked(i)} data-flow-use-rule={i + 1}>
                      Use for rule {i + 1}
                    </GhostButton>
                  ))}
                {(pending.line || pending.look?.find) && (
                  <GhostButton onClick={addForPicked} data-flow-add-text>
                    Add “wait and tap” step
                  </GhostButton>
                )}
              </>
            )}
            <GhostButton onClick={() => setPending(null)}>Cancel</GhostButton>
          </div>
        </div>
      )}

      {!recording && (
        <div className="flex flex-wrap items-center gap-2" data-flow-run>
          <button
            type="button"
            disabled={!online || mine?.live || flow.steps.length === 0}
            onClick={() => void startPhone(device!, { ...tab, flow })}
            className="inline-flex min-h-11 items-center gap-1.5 rounded-lg bg-[var(--pc-accent-fill)] px-3 text-sm font-semibold text-white disabled:opacity-50"
            data-flow-run-live
          >
            <Play className="size-3.5" aria-hidden /> Run here
          </button>
          <GhostButton disabled={!online || mine?.live || flow.steps.length === 0} onClick={() => void startPhone(device!, { ...tab, flow }, undefined, { dryRun: true })} data-flow-dry-run>
            Dry run
          </GhostButton>
          {selected && selected.enabled && (
            <GhostButton disabled={!online || mine?.live} onClick={() => void startPhone(device!, { ...tab, flow }, undefined, { fromStepId: selected.id })} data-flow-run-from>
              Test from step {selectedNumber}
            </GhostButton>
          )}
        </div>
      )}

      {(mine || events.length > 0) && !recording && (
        <div className="flex flex-col gap-1 rounded-xl border border-[var(--pc-line)] p-2 text-xs" data-flow-status>
          <p role="status" className={cn("font-medium", finished?.status === "failed" ? "text-[var(--pc-warn)]" : "text-[var(--pc-ink)]")}>
            {mine?.dryRun ? "Dry run · " : ""}
            {mine?.live
              ? `${mine.status === "paused" ? "Paused" : mine.status === "stopping" ? "Stopping" : "Running"} · step ${mine.stepIndex + 1} of ${mine.stepCount}${shown?.retry ? ` · retry ${shown.retry}` : ""}`
              : finished
                ? finished.status === "stopped"
                  ? "Stopped"
                  : finished.status === "done"
                    ? `Done: ${finished.message ?? ""}`
                    : `Failed: ${finished.message ?? ""}${shown?.reason ? ` (${shown.reason})` : ""}`
                : "Last run"}
          </p>
          {mine?.live && shown && (
            <p className="font-mono text-meta text-[var(--pc-muted)]">
              {(() => {
                const step = flow.steps.find((s) => s.id === shown.stepId);
                return step ? `${flowStepTitle(step)} · ` : "";
              })()}
              {last ? scoreOf(last, flow.steps.find((s) => s.id === last.stepId)?.find) : ""}
              {shown.frameAgeMs !== undefined ? ` · screenshot ${(shown.frameAgeMs / 1000).toFixed(1)} s old` : ""}
            </p>
          )}
          {mine?.screenshots?.length ? (
            <ul className="flex max-h-40 flex-col gap-1 overflow-y-auto" data-flow-shots>
              {mine.screenshots.map((shot, i) => (
                <li key={shot.id ?? `${shot.path}-${i}`} className="flex flex-wrap items-center gap-x-2 gap-y-1">
                  <span className="min-w-0 break-all font-mono text-meta text-[var(--pc-ink)]">
                    {mine.dryRun ? "Would save " : ""}
                    {shot.path}
                  </span>
                  <DiscordBadge shot={shot} />
                </li>
              ))}
            </ul>
          ) : null}
          {events.length > 0 && (
            <ol className="max-h-32 overflow-y-auto font-mono text-meta text-[var(--pc-muted)]" data-flow-trace>
              {events.slice(-12).map((event, i) => (
                <li key={`${event.runId}-${event.elapsedMs}-${i}`} className="truncate">
                  {describe(event)}
                </li>
              ))}
            </ol>
          )}
        </div>
      )}

      {anyLive && (
        <button
          type="button"
          onClick={() => emergencyStop(tab.id)}
          className="fixed bottom-[calc(5rem+var(--pc-safe-bottom,0px))] right-4 z-[70] inline-flex min-h-12 items-center gap-2 rounded-full bg-[var(--pc-warn)] px-5 text-sm font-semibold text-[var(--pc-on-warn)] shadow-lg"
          data-flow-emergency-stop
        >
          <OctagonX className="size-4" aria-hidden /> Emergency Stop
        </button>
      )}
    </div>
  );
}

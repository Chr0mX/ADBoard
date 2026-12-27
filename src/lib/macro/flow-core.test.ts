import { test } from "node:test";
import assert from "node:assert/strict";
import {
  areaForLine,
  boxAround,
  changeFind,
  changeKind,
  changeStepFind,
  cleanVariable,
  elementLabel,
  elementsAt,
  classifyGesture,
  contentRect,
  flowFromJson,
  flowStepSummary,
  flowStepTitle,
  insertStep,
  lineAt,
  lookOf,
  moveStep,
  newFlow,
  newFlowStep,
  newMatch,
  newNode,
  nodeFor,
  pictureAround,
  rectBetween,
  savedNames,
  screenPoint,
  stepForFound,
  stepFromGesture,
  withLook,
  type AppElement,
} from "./flow-core.ts";
import type { FlowTemplate } from "./flow-types.ts";

const near = (a: number, b: number, eps = 0.002) => assert.ok(Math.abs(a - b) <= eps, `${a} ≉ ${b}`);

test("a letterboxed picture maps the pointer onto the phone's screen", () => {
  // A 1080×2400 picture in a 400×600 box: 270 wide, centred, bars left and right.
  const content = contentRect(400, 600, 1080, 2400);
  assert.deepEqual([content.left, content.top, content.width, content.height], [65, 0, 270, 600]);
  const rect = { left: 100, top: 50, width: 400, height: 600 };
  assert.deepEqual(screenPoint(165, 50, rect, 1080, 2400), { x: 0, y: 0 });
  assert.deepEqual(screenPoint(435, 650, rect, 1080, 2400), { x: 1, y: 1 });
  assert.equal(screenPoint(120, 300, rect, 1080, 2400), null, "on the bar beside the picture");
  const middle = screenPoint(300, 350, rect, 1080, 2400)!;
  near(middle.x, 0.5);
  near(middle.y, 0.5);
});

test("scaled, resized and rotated boxes keep the same screen point", () => {
  // The same spot of the screen (25 %, 75 %) at three element sizes, and in landscape.
  for (const [width, height, w, h] of [
    [270, 600, 1080, 2400],
    [135, 300, 1080, 2400],
    [360, 640, 720, 1280],
    [600, 270, 2400, 1080],
  ]) {
    const rect = { left: 10, top: 20, width, height };
    const p = screenPoint(10 + width * 0.25, 20 + height * 0.75, rect, w, h)!;
    near(p.x, 0.25);
    near(p.y, 0.75);
  }
  assert.equal(screenPoint(0, 0, { left: 0, top: 0, width: 0, height: 0 }, 1080, 2400), null);
});

test("a press is a tap, a hold or a swipe", () => {
  const a = { x: 0.5, y: 0.8 };
  const b = { x: 0.5, y: 0.2 };
  assert.equal(classifyGesture(a, a, 120, 2).type, "tap");
  assert.deepEqual(classifyGesture(a, a, 900, 3), { type: "hold", at: a, durationMs: 900 });
  assert.deepEqual(classifyGesture(a, b, 20, 300), { type: "swipe", from: a, to: b, durationMs: 50 });
  assert.equal((classifyGesture(a, b, 60_000, 300) as { durationMs: number }).durationMs, 10_000);
  assert.deepEqual(rectBetween({ x: 0.9, y: 0.4 }, { x: 0.2, y: 1.3 }), { x: 0.2, y: 0.4, width: 0.7, height: 0.6 });
  const box = boxAround({ x: 0.05, y: 0.5 });
  assert.deepEqual(box, { x: 0, y: 0.44, width: 0.35, height: 0.12 });
});

test("a click on a text anchors to it, elsewhere it is a fixed tap", () => {
  const lines = [{ text: "Sign in", box: { x: 0.4, y: 0.6, width: 0.2, height: 0.04 } }];
  assert.equal(lineAt(lines, { x: 0.45, y: 0.62 })?.text, "Sign in");
  assert.equal(lineAt(lines, { x: 0.45, y: 0.67 })?.text, "Sign in", "just below it");
  assert.equal(lineAt(lines, { x: 0.45, y: 0.8 }), null);

  const on = stepFromGesture({ type: "tap", at: { x: 0.45, y: 0.62 } }, lines[0]);
  assert.equal(on.kind, "act");
  assert.deepEqual(on.action, { type: "tapMatch", offset: { x: 0, y: 0 } });
  assert.deepEqual(on.match?.texts, ["Sign in"]);
  assert.deepEqual(on.roi, areaForLine(lines[0].box));

  // A toggle beside the label: the offset is from the label's center.
  const beside = stepFromGesture({ type: "hold", at: { x: 0.64, y: 0.62 }, durationMs: 700 }, lines[0]);
  assert.deepEqual(beside.action, { type: "longPressMatch", offset: { x: 0.14, y: 0 }, durationMs: 700 });

  const bare = stepFromGesture({ type: "tap", at: { x: 0.1, y: 0.1 } }, null);
  assert.deepEqual(bare.action, { type: "tap", point: { x: 0.1, y: 0.1 }, durationMs: 50 });
  const swipe = stepFromGesture({ type: "swipe", from: { x: 0.5, y: 0.8 }, to: { x: 0.5, y: 0.2 }, durationMs: 300 }, lines[0]);
  assert.equal(swipe.action?.type, "swipe");
});

test("editing keeps the flow consistent", () => {
  let flow = newFlow();
  const a = newFlowStep("act", { label: "A" });
  const b = newFlowStep("action", { label: "B" });
  flow = insertStep(flow, a, null);
  flow = insertStep(flow, b, a.id);
  const c = newFlowStep("assert", { label: "C" });
  flow = insertStep(flow, c, a.id);
  assert.deepEqual(flow.steps.map((s) => s.label), ["A", "C", "B"]);
  assert.deepEqual(moveStep(flow, b.id, -1).steps.map((s) => s.label), ["A", "B", "C"]);
  assert.equal(moveStep(flow, a.id, -1), flow);

  const branch = changeKind({ ...a, match: { ...a.match!, texts: ["Allow"] } }, "branch");
  assert.deepEqual(branch.rules?.[0].match?.texts, ["Allow"]);
  assert.equal(branch.match, undefined);
  assert.equal(branch.action, undefined);
  const action = changeKind(a, "action");
  assert.equal(action.action?.type, "key", "a tap on a match makes no sense without one");
  assert.equal(action.match, undefined);
});

test("summaries say what a step waits for, does and where it goes", () => {
  const retry = newFlowStep("act", { match: { texts: ["Sign in", "Log in"], mode: "fuzzy", caseSensitive: false, minConfidence: 0, minSimilarity: 0.85 }, retries: 2 });
  const other = newFlowStep("action", { onSuccess: { go: "end" } });
  retry.onTimeout = { go: "step", stepId: other.id };
  assert.equal(flowStepSummary(retry, [retry, other]), "“Sign in” +1 → tap it · 15 s ×3 · else go to 2");
  assert.equal(flowStepSummary(other, [retry, other]), "press BACK · then done");
});

test("a flow is read from a flow file or an exported macro", () => {
  const flow = newFlow();
  assert.deepEqual(flowFromJson(JSON.stringify(flow)), flow);
  assert.deepEqual(flowFromJson(JSON.stringify({ format: "adboard-macros", version: 3, tabs: [{ name: "x", flow }] })), flow);
  assert.throws(() => flowFromJson("{ nope"), /not JSON/);
  assert.throws(() => flowFromJson(JSON.stringify({ tabs: [{}] })), /no flow/);
});

const PICTURE: FlowTemplate = { image: "iVBORw0KGgo=", screenWidth: 1080, screenHeight: 2400, minSimilarity: 0.85, scaleTolerance: 0.1 };
const AREA = { x: 0, y: 0.5, width: 1, height: 0.5 };

test("changing how a step looks leaves nothing the agent would refuse", () => {
  const text = newFlowStep("act", { match: newMatch(["Play"]), roi: AREA, action: { type: "saveText", variable: "coins" } });
  const picture = changeStepFind(text, "templateMatch");
  assert.deepEqual([picture.find, picture.match, picture.node, picture.roi], ["templateMatch", undefined, undefined, AREA]);
  assert.equal("match" in picture, false);
  assert.equal(picture.action?.type, "tapMatch", "a picture has no text to save");
  // To an element: the texts become what to read when it is not there; none typed, none kept.
  const element = changeStepFind(text, "uiNode");
  assert.deepEqual(element.match?.texts, ["Play"]);
  assert.equal(element.action?.type, "saveText");
  assert.equal("match" in changeFind({ match: newMatch([" "]) }, "uiNode"), false);
  // And back to text, without a leftover picture or element.
  const back = changeStepFind(withLook(element, { ...lookOf(element), template: PICTURE }), "ocr");
  assert.deepEqual(Object.keys(lookOf(back)), ["roi", "match"]);
  assert.equal("find" in back, false);
});

test("a step keeps its picture or element when its kind changes", () => {
  const step = newFlowStep("act", {});
  const picture = withLook(step, { find: "templateMatch", template: PICTURE, roi: AREA });
  const check = changeKind(picture, "assert");
  assert.deepEqual([check.find, check.template, check.match, check.action], ["templateMatch", PICTURE, undefined, undefined]);
  assert.equal(flowStepTitle(check), "Check picture");
  const branch = changeKind(picture, "branch");
  assert.equal(branch.find, undefined);
  assert.deepEqual(branch.rules, [{ label: "", roi: AREA, find: "templateMatch", template: PICTURE, then: { go: "next" } }]);
  // An action that needs something found cannot stay in a step that reads nothing.
  assert.equal(changeKind(newFlowStep("act", { action: { type: "saveText", variable: "x" } }), "action").action?.type, "key");
  assert.deepEqual(changeKind(newFlowStep("act", { action: { type: "text", value: "hi" } }), "action").action, { type: "text", value: "hi" });
});

test("summaries say what is looked for and what is kept", () => {
  const act = (look: object, action: object) => flowStepSummary(withLook(newFlowStep("act", { action: action as never }), look), []);
  assert.match(act({ find: "templateMatch", template: PICTURE }, { type: "tapMatch", offset: { x: 0, y: 0 } }), /^picture → tap it/);
  assert.match(act({ find: "templateMatch" }, { type: "none" }), /none yet/);
  assert.match(act({ find: "uiNode", node: newNode({ resourceId: "com.game:id/play" }) }, { type: "none" }), /^element #play → continue/);
  assert.match(act({ find: "uiNode", node: newNode({ text: "Play" }) }, { type: "none" }), /^element “Play” →/);
  assert.match(act({ match: newMatch(["(\\d+) coins"]) }, { type: "saveText", variable: "coins" }), /save it as \{coins\}/);
  const flow = { ...newFlow(), steps: [newFlowStep("act", { action: { type: "saveText", variable: "coins" } }), newFlowStep("act", { action: { type: "saveText", variable: "coins" } }), newFlowStep("act", { enabled: false, action: { type: "saveText", variable: "off" } })] };
  assert.deepEqual(savedNames(flow), ["coins"]);
  assert.equal(cleanVariable("9 lives-left!"), "livesleft");
  assert.equal(cleanVariable("a".repeat(50)).length, 32);
});

test("an element is named by its id, and by its words when the id is shared or missing", () => {
  const box = (x: number, y: number, width: number, height: number) => ({ x, y, width, height });
  const all: AppElement[] = [
    { resourceId: "com.game:id/list", enabled: true, box: box(0, 0, 1, 1) },
    { resourceId: "com.game:id/row", text: "Level 1", enabled: true, box: box(0, 0.1, 1, 0.1) },
    { resourceId: "com.game:id/row", text: "Level 2", enabled: true, box: box(0, 0.2, 1, 0.1) },
    { contentDesc: "Navigate up", class: "android.widget.ImageButton", enabled: true, box: box(0, 0, 0.1, 0.05) },
  ];
  assert.deepEqual(elementsAt(all, { x: 0.05, y: 0.02 }).map(elementLabel), ["Navigate up", "#list"]);
  assert.deepEqual(elementsAt(all, { x: 0.5, y: 0.25 }).map(elementLabel), ["Level 2", "#list"]);
  assert.deepEqual(nodeFor(all[0], all), newNode({ resourceId: "com.game:id/list" }));
  assert.deepEqual(nodeFor(all[2], all), newNode({ resourceId: "com.game:id/row", text: "Level 2" }));
  assert.deepEqual(nodeFor(all[3], all), newNode({ contentDesc: "Navigate up" }));
});

test("a tap on an icon cuts a square around it that stays on the screen", () => {
  const portrait = pictureAround({ x: 0.5, y: 0.5 }, 1080 / 2400);
  near(portrait.width * 1080, portrait.height * 2400, 3);
  const landscape = pictureAround({ x: 0.5, y: 0.5 }, 1920 / 1080);
  near(landscape.width * 1920, landscape.height * 1080, 3);
  const corner = pictureAround({ x: 0.99, y: 0.01 }, 1080 / 2400);
  assert.ok(corner.x + corner.width <= 1.001 && corner.y === 0);
  // In a corner the tap is beside the picture's middle: the step keeps that offset.
  const step = stepForFound({ type: "tap", at: { x: 0.99, y: 0.01 } }, corner, { find: "templateMatch", template: PICTURE });
  assert.ok(step.action?.type === "tapMatch" && step.action.offset.x > 0.05);
  const middle = stepForFound({ type: "hold", at: { x: 0.5, y: 0.5 }, durationMs: 900 }, portrait, { find: "templateMatch", template: PICTURE });
  assert.deepEqual(middle.action, { type: "longPressMatch", offset: { x: 0, y: 0 }, durationMs: 900 });
  assert.equal("match" in middle, false);
});

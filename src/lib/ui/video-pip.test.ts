import "../testing/tsx-loader.mjs";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { afterEach, beforeEach, test } from "node:test";

/* A stand-in for the few parts of a browser the pop-out uses. It shows what is asked of a browser and how answers are
   taken; whether a real iPhone opens the window is not something a test here can say. */

/* eslint-disable @typescript-eslint/no-explicit-any */
class FakeTrack {
  readyState = "live";
  stop() {
    this.readyState = "ended";
  }
}
class FakeStream {
  tracks = [new FakeTrack()];
  getTracks() {
    return this.tracks;
  }
  getVideoTracks() {
    return this.tracks;
  }
}
class FakeCanvas {
  width: number;
  height: number;
  streams: Array<{ fps: number; stream: FakeStream }> = [];
  drawn = 0;
  constructor(width: number, height: number) {
    [this.width, this.height] = [width, height];
  }
  captureStream(fps: number) {
    const stream = new FakeStream();
    this.streams.push({ fps, stream });
    return stream;
  }
  getContext() {
    return { drawImage: () => void (this.drawn += 1) };
  }
}
class FakeVideo extends EventTarget {
  attributes: Record<string, string> = {};
  log: string[] = [];
  style = { cssText: "" };
  dataset: Record<string, string> = {};
  readyState = 0;
  videoWidth = 0;
  videoHeight = 0;
  paused = true;
  attached = false;
  muted = false;
  playsInline = false;
  autoplay = false;
  disableRemotePlayback = false;
  tabIndex = 0;
  private src: unknown = null;
  /** The size is known at once, later, or never. */
  static loads: "now" | "later" | "never" = "now";
  /** What the video was when it got its first source. */
  atSource: Record<string, unknown> | null = null;
  get srcObject() {
    return this.src;
  }
  set srcObject(value: unknown) {
    this.src = value;
    this.log.push(value ? "source" : "no source");
    if (!value) [this.readyState, this.videoWidth] = [0, 0];
    else {
      this.atSource ??= { muted: this.muted, playsInline: this.playsInline, autoplay: this.autoplay, remote: this.disableRemotePlayback, attached: this.attached, inline: this.attributes.playsinline };
      const load = () => ([this.readyState, this.videoWidth, this.videoHeight] = [2, 90, 160]);
      if (FakeVideo.loads === "now") load();
      else if (FakeVideo.loads === "later") setTimeout(load, 80);
    }
  }
  setAttribute(name: string, value: string) {
    this.attributes[name] = value;
  }
  play() {
    this.log.push("play");
    this.paused = false;
    return Promise.resolve();
  }
  pause() {
    this.paused = true;
  }
  remove() {
    this.attached = false;
  }
}

let kind: "chromium" | "webkit" | "webkit-off" | "none";
let refuse: { name: string } | null;
let silent: boolean;
let videos: FakeVideo[];
let doc: any;
const unhandled: unknown[] = [];
process.on("unhandledRejection", (why) => unhandled.push(why));

function make(): FakeVideo {
  const video: any = new FakeVideo();
  const standard = () => {
    video.requestPictureInPicture = () => {
      video.log.push("request");
      if (refuse) return Promise.reject(refuse);
      doc.pictureInPictureElement = video;
      video.dispatchEvent(new Event("enterpictureinpicture"));
      return Promise.resolve({});
    };
  };
  if (kind === "chromium") standard();
  if (kind.startsWith("webkit")) {
    standard(); // iPhones have both.
    video.webkitPresentationMode = "inline";
    // As in WebKit: no for a video with nothing loaded, whatever the device can do.
    const can = () => kind === "webkit" && video.readyState >= 1;
    video.webkitSupportsPresentationMode = (mode: string) => can() && mode === "picture-in-picture";
    video.webkitSetPresentationMode = (mode: string) => {
      video.log.push(`webkit ${mode}`);
      if (refuse) throw refuse;
      if (silent || (mode !== "inline" && !can())) return;
      video.webkitPresentationMode = mode;
      video.dispatchEvent(new Event("webkitpresentationmodechanged"));
    };
  }
  videos.push(video);
  return video;
}

beforeEach(() => {
  [kind, refuse, silent, videos] = ["chromium", null, false, []];
  FakeVideo.loads = "now";
  doc = {
    pictureInPictureEnabled: true,
    pictureInPictureElement: null,
    createElement: make,
    body: { appendChild: (video: FakeVideo) => (video.attached = true) },
    exitPictureInPicture: async () => {
      const video = doc.pictureInPictureElement;
      doc.pictureInPictureElement = null;
      video?.dispatchEvent(new Event("leavepictureinpicture"));
    },
  };
  Object.assign(globalThis, { document: doc, window: new EventTarget(), HTMLCanvasElement: FakeCanvas });
});

const { CanvasPip, NO_PICTURE, isIosWebkit, pipErrorText, pipSupport, videoPoppedOut } = await import("./video-pip");
const { createElement: h } = await import("react");
const { renderToStaticMarkup: draw } = await import("react-dom/server");
const { PopOutNotice, PopOutPrompt, continueInSafari, popOutModel } = await import("@/components/adboard/pop-out");

const open: Array<{ destroy(): void }> = [];
const player = (canvas: any) => {
  const held = { canvas };
  const pip = new CanvasPip(() => held.canvas);
  open.push(pip);
  return { pip, held };
};
afterEach(() => {
  for (const pip of open.splice(0)) pip.destroy();
  assert.deepEqual(unhandled.splice(0), [], "no rejection is left alone");
});
const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));
const phone = () => new FakeCanvas(900, 1600);

test("each browser gets the way that works there", () => {
  const mode = (k: typeof kind, enabled = true) => {
    kind = k;
    return pipSupport(make() as any, { pictureInPictureEnabled: enabled } as any);
  };
  assert.equal(mode("chromium").mode, "standard");
  assert.equal(mode("webkit").mode, "webkit", "both are there on an iPhone: WebKit's own is used");
  assert.equal(mode("webkit-off").mode, "webkit", "an empty video cannot tell yet");
  assert.match(mode("none").reason, /no picture-in-picture/);
  assert.match(mode("chromium", false).reason, /switched off/);
  (globalThis as any).HTMLCanvasElement = class {};
  assert.match(mode("webkit").reason, /cannot pop out live video/);
});

test("an iPad that says it is a Mac is an iPad", () => {
  assert.ok(isIosWebkit({ userAgent: "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X)", maxTouchPoints: 5 }));
  assert.ok(isIosWebkit({ userAgent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)", maxTouchPoints: 5 }));
  assert.ok(!isIosWebkit({ userAgent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)", maxTouchPoints: 0 }));
  assert.ok(!isIosWebkit({ userAgent: "Mozilla/5.0 (Linux; Android 15)", maxTouchPoints: 5 }));
});

test("the hidden video is set up before it gets a source, and is in the page", async () => {
  const canvas = phone();
  await player(canvas).pip.open();
  const [video] = videos;
  assert.deepEqual(video.atSource, { muted: true, playsInline: true, autoplay: true, remote: true, attached: true, inline: "" });
  assert.equal(video.attributes["webkit-playsinline"], "");
  assert.equal(video.attributes["aria-hidden"], "true");
  assert.equal(video.tabIndex, -1);
  assert.match(video.style.cssText, /width:16px;height:9px;opacity:0\.01;pointer-events:none/);
  assert.doesNotMatch(video.style.cssText, /display|visibility/);
  assert.equal(canvas.streams[0].fps, 30);
  assert.ok(canvas.drawn > 0, "a still screen is drawn once more, or the capture would be empty");
});

test("Chrome and Edge: in, out, and out from the window itself", async () => {
  const canvas = phone();
  const { pip } = player(canvas);
  let told = 0;
  pip.subscribe(() => (told += 1));
  assert.equal(await pip.open(), null);
  assert.ok(pip.isActive() && videoPoppedOut());
  pip.close();
  assert.ok(!pip.isActive() && !videoPoppedOut());
  assert.equal(canvas.streams[0].stream.tracks[0].readyState, "ended");
  assert.equal(videos[0].srcObject, null);
  await pip.open();
  await doc.exitPictureInPicture();
  assert.equal(pip.isActive(), false);
  assert.equal(told, 4);
  assert.equal(videos.length, 1, "one video for each player");
});

test("Safari: the window is asked for inside the tap, and its own close is noticed", async () => {
  kind = "webkit";
  const { pip } = player(phone());
  pip.keepReady(true);
  const [video] = videos;
  assert.ok(!pip.isActive() && !videoPoppedOut());
  video.log = [];
  const answer = pip.open();
  assert.deepEqual(video.log, ["play", "webkit picture-in-picture"], "nothing is awaited before");
  assert.equal(await answer, null);
  assert.ok(pip.isActive() && videoPoppedOut());
  (video as any).webkitPresentationMode = "inline";
  video.dispatchEvent(new Event("webkitpresentationmodechanged"));
  assert.equal(pip.isActive(), false);
  assert.notEqual(video.srcObject, null, "still ready for the next tap");
  await pip.open();
  pip.close();
  assert.equal(video.log.at(-2), "webkit inline");
  pip.keepReady(false);
  assert.equal(video.srcObject, null);
});

test("outside Safari nothing is captured before the tap", () => {
  const canvas = phone();
  player(canvas).pip.keepReady(true);
  assert.equal(canvas.streams.length, 0);
});

test("a video that is not ready yet is waited for, and said when it never is", async () => {
  FakeVideo.loads = "later";
  assert.equal(await player(phone()).pip.open(), null);
  kind = "webkit";
  FakeVideo.loads = "never";
  const { pip } = player(phone());
  assert.match((await pip.open())!, /Tap Pop out once more/);
  assert.equal(videos.at(-1)!.srcObject, null);
});

test("without a picture there is no black window", async () => {
  for (const canvas of [null, new FakeCanvas(0, 0), new FakeCanvas(900, 0)]) assert.equal(await player(canvas).pip.open(), NO_PICTURE);
  assert.ok(videos.every((video) => !video.log.includes("request") && !video.log.includes("source")));
});

test("every refusal is told, and leaves nothing running", async () => {
  for (const k of ["chromium", "webkit"] as const) {
    kind = k;
    refuse = Object.assign(new Error("no"), { name: "NotAllowedError" });
    const canvas = phone();
    const { pip } = player(canvas);
    assert.match((await pip.open())!, /refused the pop-out/, k);
    assert.equal(pip.isActive(), false);
    assert.equal(canvas.streams[0].stream.tracks[0].readyState, "ended");
    refuse = null;
    assert.equal(await pip.open(), null, "and the next tap works");
  }
  [kind, silent] = ["webkit", true];
  assert.match((await player(phone()).pip.open())!, /did not open/, "WebKit can also just do nothing");
  [kind, silent] = ["webkit-off", false];
  assert.match((await player(phone()).pip.open())!, /does not allow picture-in-picture/, "asked with a picture loaded");
  kind = "none";
  assert.match((await player(phone()).pip.open())!, /no picture-in-picture/);
  assert.match(pipErrorText({ name: "InvalidStateError" }), /not ready/);
  assert.match(pipErrorText(new Error("odd")), /did not open: odd/);
});

test("a replaced canvas, an ended capture and a turned phone keep the window fed", async () => {
  const first = phone();
  const { pip, held } = player(first);
  await pip.open();
  const [video] = videos;
  const second = phone();
  held.canvas = null;
  await wait(1100);
  assert.ok(pip.isActive() && video.srcObject, "reconnecting: the last picture stays");
  held.canvas = second;
  await wait(1100);
  assert.equal(second.streams.length, 1);
  assert.equal(first.streams[0].stream.tracks[0].readyState, "ended");
  second.streams[0].stream.tracks[0].stop();
  await wait(1100);
  assert.equal(second.streams.length, 2);
  [second.width, second.height] = [1600, 900];
  await wait(2200);
  assert.ok(second.streams.length >= 3, "the capture kept the old shape");
  assert.ok(pip.isActive() && !video.log.includes("no source"));
  assert.equal(videos.length, 1);
});

test("another phone, or leaving the page, closes the window and frees everything", async () => {
  for (const k of ["chromium", "webkit"] as const) {
    kind = k;
    const canvas = phone();
    const { pip } = player(canvas);
    pip.keepReady(true);
    await pip.open();
    const video = videos.at(-1)! as any;
    pip.destroy();
    assert.ok(!pip.isActive() && !videoPoppedOut());
    assert.ok(k === "webkit" ? video.webkitPresentationMode === "inline" : doc.pictureInPictureElement === null);
    assert.equal(video.attached, false);
    assert.equal(video.srcObject, null);
    assert.ok(canvas.streams.every(({ stream }) => stream.tracks[0].readyState === "ended"));
  }
  kind = "chromium";
  const { pip } = player(phone());
  await pip.open();
  window.dispatchEvent(new Event("pagehide"));
  assert.equal(pip.isActive(), false);
});

const { inSafari, popOutAddress, readPopOutAsk } = await import("./pop-out-link");
const { safeNext } = await import("@/lib/api/next-url");
const text = (html: string) => html.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ");
test("the tool names the phone and waits for its first picture; watching is enough to press it", () => {
  const model = (extra: object) => popOutModel({ name: "S24", active: false, ready: true, offline: false, toggle() {}, ...extra });
  // Nothing about a person's level goes in, so View Only can press it.
  assert.deepEqual([model({}).disabled, model({}).label], [false, "Pop out (always on top): S24"]);
  assert.deepEqual([model({ ready: false }).disabled, model({ ready: false }).label], [true, "Pop out (always on top): S24. No picture yet"]);
  assert.equal(model({ offline: true }).waiting, "Offline");
  assert.deepEqual([model({ active: true, ready: false }).disabled, model({ active: true }).label], [false, "Exit pop out: S24"]);
});

test("the phone app has one Pop out, in Tools, and not a second one above the phone", () => {
  const read = (file: string) => readFileSync(new URL(file, import.meta.url), "utf8");
  assert.doesNotMatch(read("../../components/adboard-m/mobile-app.tsx"), /PopOutButton|data-pip-toggle/);
  assert.match(read("../../components/adboard/floating/tools-model.tsx"), /id: "pip"/);
});

test("the message says it only shows, what an iPhone may do, and why it did not open", () => {
  const notice = (extra: object) => text(draw(h(PopOutNotice, { name: "S24", active: true, ios: false, error: null, onExit() {}, onClearError() {}, ...extra })));
  assert.match(notice({}), /S24 is popped out\. View-only window — taps and swipes stay inside ADBoard\./);
  assert.doesNotMatch(notice({}), /iPhone/);
  assert.match(notice({ ios: true }), /may pause live canvas frames/);
  assert.match(notice({ active: false, error: "The browser refused the pop-out." }), /refused/);
  assert.equal(notice({ active: false }), "");
});

test("WebKit is asked about the picture that is there, and an empty video is not a yes", async () => {
  kind = "webkit";
  const { pip } = player(phone());
  assert.equal(pip.allowed(), false);
  pip.keepReady(true);
  assert.equal(pip.allowed(), true);
  kind = "webkit-off"; // the Home Screen app, with the picture loaded
  assert.equal(pip.allowed(), false);
  kind = "chromium";
  assert.equal(player(phone()).pip.allowed(), false);
});

test("the address for Safari carries the phone there, through sign-in, and only once", () => {
  for (const id of ["s24", "192.168.1.5:5555", "R5#vd1", "a b&c=d?"]) {
    const address = popOutAddress("https://adboard.example", id);
    assert.match(address, /^https:\/\/adboard\.example\/m\/control\/\?popout=/);
    assert.equal(inSafari(address), `x-safari-${address}`);
    assert.deepEqual(readPopOutAsk(address), { deviceId: id, rest: "/m/control/" });
    const path = address.slice("https://adboard.example".length);
    assert.equal(safeNext(path), path);
  }
  assert.equal(inSafari("http://192.168.1.2:3847/m/control/?popout=a"), null, "Safari has no such address for http");
  assert.equal(readPopOutAsk("https://x/m/control/"), null);
  assert.deepEqual(readPopOutAsk("https://x/m/control/?a=1&popout=s24"), { deviceId: "s24", rest: "/m/control/?a=1" });
});

test("the large button waits for the picture, and says when the phone is not there", () => {
  const prompt = (model: object | null, error: string | null = null) => draw(h(PopOutPrompt, { popOut: model && popOutModel({ name: "S24", active: false, ready: true, offline: false, toggle() {}, ...model }), name: "S24", error, onClose() {} }));
  assert.match(text(prompt({})), /Tap to pop out S24 floats above your other apps\. Keep this tab open\. Not now/);
  assert.doesNotMatch(prompt({}), / disabled=""/);
  assert.match(text(prompt({ ready: false })), /Waiting for the picture/);
  assert.match(prompt({ ready: false }), / disabled=""/);
  assert.match(text(prompt({ offline: true })), /S24 is offline/);
  assert.match(text(prompt({}, "The browser refused the pop-out.")), /refused/);
  assert.match(text(prompt(null)), /not here.*Close/);
});

test("Safari is opened by the tap itself, and the address stays for when it did not open", () => {
  const went: string[] = [];
  const link = { href: "", click: () => void went.push(link.href), remove() {} };
  Object.assign(globalThis, { document: { createElement: () => link, body: { appendChild() {} } }, window: { location: { origin: "https://adboard.example" } } });
  const said = continueInSafari("s24");
  assert.deepEqual(went, ["x-safari-https://adboard.example/m/control/?popout=s24"]);
  assert.match(said.text, /does not allow Pop out in installed apps/);
  assert.equal(said.address, "https://adboard.example/m/control/?popout=s24");
  Object.assign(globalThis, { window: { location: { origin: "http://192.168.1.2:3847" } } });
  assert.match(continueInSafari("s24").text, /Open this address in Safari/);
  assert.equal(went.length, 1);
});

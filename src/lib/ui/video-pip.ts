/*
 * Pop out: a live canvas in the system's picture-in-picture window, which floats above other apps. Shared by the desktop
 * page and the phone app. It only shows the picture: nothing tapped in that window reaches ADBoard.
 *
 * The window belongs to a <video>, so the canvas is captured into one. Two ways to open it:
 * - `webkit`: Safari on iPhone, iPad and Mac (`webkitSetPresentationMode`). Preferred wherever it exists: WebKit also has
 *   the standard call, which has failed on iPhones where this one works.
 * - `standard`: Chrome and Edge, on phones too (`requestPictureInPicture`).
 *
 * WebKit opens the window only inside the tap itself, and only for a video that already knows its size. So on WebKit the
 * video is kept ready while a live picture is on screen (`keepReady`), and the tap calls it with nothing awaited before.
 * The price is that the canvas is captured the whole time there. Elsewhere it is captured only while popped out.
 */

export type PipMode = "webkit" | "standard" | "unsupported";

/** What Safari has and the DOM types do not. */
interface WebkitVideo {
  webkitSupportsPresentationMode?: (mode: string) => boolean;
  webkitSetPresentationMode?: (mode: string) => void;
  webkitPresentationMode?: string;
}
type PipVideo = HTMLVideoElement & WebkitVideo;

const PIP = "picture-in-picture";
/** More only heats the phone: the pop-out is small. */
export const CAPTURE_FPS = 30;
/** How often a running pop-out is looked after. */
const CARE_MS = 1000;
/** WebKit's permission from a tap does not last; past this a second tap is needed. */
const WEBKIT_READY_MS = 700;
const STANDARD_READY_MS = 3000;
const CONFIRM_MS = 2000;

export const NO_PICTURE = "No live picture to pop out yet. Wait until the phone's screen shows, then try again.";
const WEBKIT_NO = "This device does not allow picture-in-picture for this picture. Check Settings, General, Picture in Picture, and that ADBoard is opened in Safari.";
const TAP_AGAIN = "The pop-out was getting ready. Tap Pop out once more.";

export function pipSupport(video: HTMLVideoElement, doc: Document = document): { mode: PipMode; reason: string } {
  const webkit = video as PipVideo;
  if (typeof (globalThis.HTMLCanvasElement?.prototype as { captureStream?: unknown } | undefined)?.captureStream !== "function") {
    return { mode: "unsupported", reason: "This browser cannot pop out live video. Use Safari, Chrome or Edge, kept up to date." };
  }
  if (typeof webkit.webkitSupportsPresentationMode === "function" && typeof webkit.webkitSetPresentationMode === "function") {
    // Not asked here: WebKit says no for every video that has nothing loaded (`if (!player) return false` in its
    // HTMLVideoElement::supportsFullscreen). `request` asks once there is a picture.
    return { mode: "webkit", reason: "" };
  }
  if (typeof video.requestPictureInPicture !== "function") {
    return { mode: "unsupported", reason: "This browser has no picture-in-picture for web pages. Use Safari, Chrome or Edge." };
  }
  return doc.pictureInPictureEnabled
    ? { mode: "standard", reason: "" }
    : { mode: "unsupported", reason: "Picture-in-picture is switched off in this browser or for this page." };
}

export function isIosWebkit(nav: Pick<Navigator, "userAgent" | "maxTouchPoints"> = navigator): boolean {
  // An iPad says it is a Mac, and no Mac has a touch screen.
  return /iPhone|iPad|iPod/.test(nav.userAgent) || (/Macintosh/.test(nav.userAgent) && nav.maxTouchPoints > 1);
}

/** A refusal in words a person can act on. */
export function pipErrorText(error: unknown): string {
  const name = (error as { name?: string } | null)?.name;
  if (name === "NotAllowedError") return "The browser refused the pop-out. Tap Pop out once more.";
  if (name === "InvalidStateError") return "The live picture was not ready to pop out. Try again in a moment.";
  if (name === "NotSupportedError") return "This browser cannot pop out live video.";
  const message = error instanceof Error ? error.message : "";
  return `The pop-out did not open${message ? `: ${message}` : ""}.`;
}

/** Videos floating now. The video hub keeps full-size pictures for them; Safari has no `pictureInPictureElement` for its own way. */
const floating = new Set<HTMLVideoElement>();
export function videoPoppedOut(): boolean {
  return floating.size > 0;
}

/** The element the system shows. It has to be in the page and not `display: none`, or WebKit refuses it. */
export function createPipVideo(): HTMLVideoElement {
  const video = document.createElement("video");
  video.muted = true;
  video.setAttribute("muted", "");
  video.playsInline = true;
  video.setAttribute("playsinline", "");
  video.setAttribute("webkit-playsinline", "");
  video.autoplay = true;
  // Without this iOS may offer AirPlay instead.
  video.disableRemotePlayback = true;
  video.setAttribute("aria-hidden", "true");
  video.tabIndex = -1;
  video.dataset.pipVideo = "1";
  video.style.cssText = "position:fixed;right:0;bottom:0;width:16px;height:9px;opacity:0.01;pointer-events:none;z-index:-1";
  document.body.appendChild(video);
  return video;
}

/** Draw the canvas onto itself: a capture only sends what is drawn, and a phone's still screen draws nothing. */
function redraw(canvas: HTMLCanvasElement) {
  if (canvas.width > 0 && canvas.height > 0) canvas.getContext("2d")?.drawImage(canvas, 0, 0);
}

const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

/** One player's pop-out. `source` is asked again whenever needed, since the page may replace its canvas. */
export class CanvasPip {
  private video: PipVideo | null = null;
  private stream: MediaStream | null = null;
  private bound: HTMLCanvasElement | null = null;
  private care: ReturnType<typeof setInterval> | null = null;
  private ready = false;
  private opening = false;
  private misshapen = 0;
  private on = false;
  private readonly listeners = new Set<() => void>();

  constructor(private readonly source: () => HTMLCanvasElement | null) {}

  subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => void this.listeners.delete(listener);
  };
  isActive = () => this.on;

  /** Would WebKit open the window now? Only a video with a picture can tell, so "no" can also mean "not yet". */
  allowed(): boolean {
    return this.sized() && this.video?.webkitSupportsPresentationMode?.(PIP) === true;
  }

  /** WebKit only: have the video loaded before anybody taps. */
  keepReady(on: boolean) {
    this.ready = on;
    if (on) {
      if (pipSupport(this.element()).mode !== "webkit") return;
      this.startCare();
      this.look();
    } else if (!this.on && !this.opening) this.release();
  }

  /** Open the window. Call it from the tap itself. Resolves to null, or to why it did not open. */
  open(): Promise<string | null> {
    if (this.on || this.opening) return Promise.resolve(null);
    const video = this.element();
    const { mode, reason } = pipSupport(video);
    if (mode === "unsupported") return Promise.resolve(reason);
    const canvas = this.source();
    if (!canvas || canvas.width === 0 || canvas.height === 0) return Promise.resolve(NO_PICTURE);
    this.opening = true;
    let asked: Promise<string | null>;
    try {
      if (this.bound !== canvas || !this.capturing()) this.bind(canvas);
      else this.play();
      this.startCare();
      // Nothing may be awaited before this on WebKit: the tap's permission would be gone.
      asked = this.sized() ? this.request(mode) : this.whenSized(mode);
    } catch (error) {
      asked = Promise.resolve(pipErrorText(error));
    }
    return asked
      .catch(pipErrorText)
      .then((why) => {
        this.opening = false;
        if (!this.on && !this.ready) this.release();
        return why;
      });
  }

  close() {
    const video = this.video;
    if (!video) return;
    try {
      if (video.webkitPresentationMode === PIP) video.webkitSetPresentationMode?.("inline");
      else if (document.pictureInPictureElement === video) void document.exitPictureInPicture().catch(() => {});
    } catch {
      // Already gone.
    }
  }

  /** The player is gone, or shows another phone: close the window and let go of everything. */
  destroy = () => {
    this.ready = false;
    this.close();
    this.setActive(false);
    this.release();
    const video = this.video;
    if (!video) return;
    this.video = null;
    for (const [type, listener] of this.events) video.removeEventListener(type, listener);
    window.removeEventListener("pagehide", this.pageHides);
    window.removeEventListener("pageshow", this.pageShows);
    video.remove();
  };

  private readonly pageHides = () => {
    this.close();
    this.setActive(false);
    this.release();
  };
  /** Back from the browser's page cache: nothing is mounted again, so get ready again here. */
  private readonly pageShows = () => {
    if (this.ready) this.keepReady(true);
  };

  private readonly events: Array<[string, () => void]> = [
    ["enterpictureinpicture", () => this.setActive(true)],
    ["leavepictureinpicture", () => this.left()],
    ["webkitpresentationmodechanged", () => (this.video?.webkitPresentationMode === PIP ? this.setActive(true) : this.left())],
  ];

  private element(): PipVideo {
    if (this.video) return this.video;
    const video = createPipVideo() as PipVideo;
    for (const [type, listener] of this.events) video.addEventListener(type, listener);
    window.addEventListener("pagehide", this.pageHides);
    window.addEventListener("pageshow", this.pageShows);
    this.video = video;
    return video;
  }

  private setActive(on: boolean) {
    if (on && this.video) floating.add(this.video);
    else if (this.video) floating.delete(this.video);
    if (this.on === on) return;
    this.on = on;
    this.listeners.forEach((listener) => listener());
  }

  private left() {
    this.setActive(false);
    if (!this.ready) this.release();
    // iOS pauses a video whose window was closed.
    else this.play();
  }

  private play() {
    // May stay pending on a tiny video; the window does not need it to be done.
    void this.video?.play()?.catch(() => {});
  }

  private capturing() {
    return this.stream?.getVideoTracks().some((track) => track.readyState === "live") ?? false;
  }

  private sized() {
    return !!this.video && this.video.readyState >= 1 && this.video.videoWidth > 0;
  }

  private bind(canvas: HTMLCanvasElement) {
    const before = this.stream;
    this.stream = canvas.captureStream(CAPTURE_FPS);
    this.bound = canvas;
    this.misshapen = 0;
    // The window stays open while its video changes source.
    this.element().srcObject = this.stream;
    before?.getTracks().forEach((track) => track.stop());
    this.play();
    redraw(canvas);
  }

  private release() {
    if (this.care) clearInterval(this.care);
    this.care = null;
    this.stream?.getTracks().forEach((track) => track.stop());
    this.stream = null;
    this.bound = null;
    if (this.video) {
      this.video.pause();
      this.video.srcObject = null;
    }
  }

  private async whenSized(mode: PipMode): Promise<string | null> {
    const until = Date.now() + (mode === "webkit" ? WEBKIT_READY_MS : STANDARD_READY_MS);
    while (!this.sized()) {
      if (!this.video) return null;
      if (Date.now() >= until) return mode === "webkit" ? TAP_AGAIN : "The live picture did not start. Try again in a moment.";
      if (this.bound) redraw(this.bound);
      await sleep(50);
    }
    return this.request(mode);
  }

  private request(mode: PipMode): Promise<string | null> {
    const video = this.video!;
    if (mode === "standard") return video.requestPictureInPicture().then(() => null);
    if (!video.webkitSupportsPresentationMode!(PIP)) return Promise.resolve(WEBKIT_NO);
    video.webkitSetPresentationMode!(PIP);
    // This call says nothing about how it went.
    return this.confirmed();
  }

  private async confirmed(): Promise<string | null> {
    const until = Date.now() + CONFIRM_MS;
    while (!this.on) {
      if (!this.video) return null;
      if (this.video.webkitPresentationMode === PIP) this.setActive(true);
      else if (Date.now() >= until) return "The pop-out window did not open. Tap Pop out once more, and check that Picture in Picture is on in the device's settings.";
      else await sleep(50);
    }
    return null;
  }

  private startCare() {
    this.care ??= setInterval(() => this.look(), CARE_MS);
  }

  /** Keep the picture coming: a replaced canvas, an ended capture, a size the capture missed, a still screen. */
  private look() {
    const video = this.video;
    if (!video) return;
    if (this.on && video.webkitPresentationMode !== undefined && video.webkitPresentationMode !== PIP && document.pictureInPictureElement !== video) {
      this.left();
      return;
    }
    // No canvas: the stream is reconnecting. The window keeps the last picture until there is one again.
    const canvas = this.source();
    if (!canvas || canvas.width === 0 || canvas.height === 0) return;
    if (canvas !== this.bound || !this.capturing()) {
      this.bind(canvas);
      return;
    }
    const shape = video.videoWidth / (video.videoHeight || 1);
    const wanted = canvas.width / canvas.height;
    this.misshapen = video.videoWidth > 0 && Math.abs(shape / wanted - 1) > 0.05 ? this.misshapen + 1 : 0;
    if (this.misshapen >= 2) this.bind(canvas);
    else {
      if (this.on && video.paused) this.play();
      redraw(canvas);
    }
  }
}

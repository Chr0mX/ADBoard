"use client";

import { useCallback, useSyncExternalStore } from "react";
import {
  annexBHasVcl,
  annexBIsIdr,
  annexBToAvcc,
  buildAvcDecoderConfig,
  codecStringFromSps,
  extractSpsPps,
  spsDimensions,
  splitAnnexBNals,
} from "@/lib/video/h264";
import { MseH264Player, type MsePlaybackHealth } from "@/lib/video/mse-player";
import { withTimeout } from "@/lib/api/timeout";
import { videoPoppedOut } from "@/lib/ui/video-pip";
import { nextVideoSize, type TrackedVideoSize } from "@/lib/video/fit-box";
import { RESUME_QUEUE, admitFrame, newDecodeGate } from "@/lib/video/backpressure";
import { postVideoRefresh } from "@/lib/scrcpy/client";
import { agentBaseUrl, agentFetch, agentWsUrl, agentWsProtocols, forgetAgentToken } from "@/lib/api/auth";
import type { StreamStats } from "@/lib/devices/types";
import { createFrameSlot } from "@/lib/video/frame-slot-core";
import { fittedSize, nextCanvasSize } from "@/lib/video/canvas-size-core";
import { HEVC_KEY, HEVC_PROBE, HEVC_QUERY, RESYNC_MESSAGE, TROUBLE_LIMIT, TROUBLE_MS, catchingUp, hevcFails, hevcUnit } from "@/lib/video/hevc";
import { accelPreference, createErrorWindow, fallbackMode, parseAccelMode } from "@/lib/video/decoder-config-core";
import {
  DEFAULT_BACKGROUND_POLICY,
  SUSPEND_GRACE_MS,
  backgroundFrameDue,
  decodeStallStep,
  keepsSocketInBackground,
  keyframeAskDue,
  newSocketVideoState,
  onStatusFrame,
  needsKeyframeAfter,
  onVisibilityChange,
  readBackgroundPolicy,
  recoveryStep,
  shouldSuspend,
  stallAction,
  viewerMessage,
  type BackgroundPolicy,
  type DecodeStallState,
  type KeyframeReason,
  type SocketVideoState,
  type StreamMode,
} from "@/lib/video/stream-policy-core";
import { createBackoff, isStale } from "@/lib/api/reconnect-core";
import {
  agentLinkState,
  deviceReadiness,
  onAgentLink,
  onFleetStatuses,
  registerStreamCensus,
  reportAgentTrouble,
  reportInstance,
  startAgentLink,
  type LinkEvent,
} from "@/lib/api/agent-link";
import { GATE_MAX_WAIT_MS, mayConnect, reconnectSpreadMs } from "@/lib/api/agent-link-core";
import {
  classify as classifyHealth,
  decide as decideHealth,
  newHealthTracker,
  observe as observeHealth,
  type HealthCounts,
  type HealthTracker,
  type VideoHealth,
} from "@/lib/video/video-health-core";
import { closeInitiator, closeKind, describeClose, retryDelayMs, shouldForgetToken, type CloseKind, type CloseRecord } from "@/lib/video/close-core";
import {
  markInput,
  newStreamPerf,
  type AgentResetStats,
  recordMessage,
  recordPaint,
  recordQueue,
  renderCountsSnapshot,
  snapshotPerf,
  type StreamPerfSnapshot,
} from "@/lib/video/perf-core";

/*
 * One live stream per phone per page. Every view of a phone (main screen,
 * grid tile, macro preview) shares one WebSocket and one decoder; each decoded
 * picture is painted into all of their canvases. Before this, each view
 * decoded the same stream again, which on an iPhone doubled the work.
 */

export type VideoStreamState = "idle" | "starting" | "streaming" | "error";

function sameBytes(a: Uint8Array, b: Uint8Array): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i += 1) if (a[i] !== b[i]) return false;
  return true;
}

export interface VideoStatusMessage {
  serial: string;
  stream: VideoStreamState;
  note: string;
  backend: string;
  codec?: string;
  codecString?: string;
  width?: number;
  height?: number;
  framing?: string;
  /** Seconds between repeats of this frame (newer agents). Silence for three beats means a dead socket. */
  heartbeat?: number;
  /** The agent process (changes when it restarts). */
  instance?: string;
  /** Heartbeats only: the phone's keyframe resets as the agent counts them (see agent reset_gate). */
  resets?: AgentResetStats;
  /** Heartbeats only: frames the phone produced, how long ago the last one, and frames sent to this socket. */
  sourceFrames?: number;
  sourceIdleMs?: number | null;
  sentFrames?: number;
  heldBack?: number;
  waitingForKeyframe?: boolean;
  /** HEVC: this many of the next pictures only bring the decoder to where the phone is. */
  catchUp?: number;
}

export type VideoDecodeState =
  | "connecting"
  | "waiting"
  | "decoding"
  | "unsupported"
  | "error"
  | "idle";

export interface VideoState {
  status: VideoStatusMessage | null;
  decodeState: VideoDecodeState;
  error: string | null;
  /** Decoded frame size. The click target uses this so taps match the picture. */
  frameSize: { width: number; height: number } | null;
  /** Latest tracked size, set as soon as SPS or a status frame arrives. */
  size: TrackedVideoSize | null;
}

export const IDLE_VIDEO: VideoState = {
  status: null,
  decodeState: "idle",
  error: null,
  frameSize: null,
  size: null,
};

export interface VideoView {
  canvas(): HTMLCanvasElement | null;
  onState(state: VideoState): void;
  /** False while this view is scrolled out of sight or hidden. Absent means always shown. */
  visible?(): boolean;
  /** Forget what the view believes about its visibility and look again (its observer can miss a change). */
  resetVisibility?(): void;
}

/** Keep a stream this long after its last view leaves (view switches, Strict Mode). */
/** A page reports each kind of video problem to the agent at most this often per phone. */
const VIDEO_REPORT_EVERY_MS = 15_000;
const LINGER_MS = 1500;
/** At most one keyframe request per stream in this window. */

function webCodecsSupported(): boolean {
  return (
    typeof window !== "undefined" &&
    typeof (window as unknown as { VideoDecoder?: unknown }).VideoDecoder === "function"
  );
}

type VideoCodec = "h264" | "hevc";

/** Phones whose HEVC did not work in this page: they are asked for as H.264 until it is loaded again. */
const hevcRefused = new Set<string>();
let hevcProbe: Promise<boolean> | null = null;

/** Can this browser decode an iPhone's own video? Asked once. Plain http:// has no WebCodecs, so never there. */
function hevcDecodable(): Promise<boolean> {
  if (!webCodecsSupported()) return Promise.resolve(false);
  try {
    if (window.localStorage.getItem(HEVC_KEY) === "off") return Promise.resolve(false);
  } catch {
    // no storage: find out as usual
  }
  // A browser that does not answer must not hold up the first picture: it gets H.264.
  hevcProbe ??= withTimeout(VideoDecoder.isConfigSupported({ ...HEVC_PROBE }), 500).then(
    (answer) => answer.supported === true,
    () => false,
  );
  return hevcProbe;
}

function mseSupported(): boolean {
  return (
    typeof window !== "undefined" &&
    typeof MediaSource !== "undefined" &&
    MediaSource.isTypeSupported('video/mp4; codecs="avc1.42E01E"')
  );
}

/** A picture-in-picture window shows the stream even while the page itself is hidden. */
function pipActive() {
  if (typeof document === "undefined") return false;
  if (document.pictureInPictureElement || videoPoppedOut()) return true;
  const docPip = (window as unknown as { documentPictureInPicture?: { window?: unknown } }).documentPictureInPicture;
  return Boolean(docPip?.window);
}

/** Saved by Settings → Video / Performance (per browser); read here so the first stream already follows it. */
export const BG_PAUSE_KEY = "adboard-video-bg-pause";
export const BG_FPS_KEY = "adboard-video-bg-fps";

let backgroundPolicy: BackgroundPolicy = (() => {
  if (typeof window === "undefined") return DEFAULT_BACKGROUND_POLICY;
  try {
    return readBackgroundPolicy(window.localStorage.getItem(BG_PAUSE_KEY), window.localStorage.getItem(BG_FPS_KEY));
  } catch {
    return DEFAULT_BACKGROUND_POLICY;
  }
})();

export function getBackgroundVideoPolicy(): BackgroundPolicy {
  return backgroundPolicy;
}

/** The setting changed: every stream looks at its situation again (the foreground is untouched). */
export function setBackgroundVideoPolicy(next: BackgroundPolicy) {
  if (next.pause === backgroundPolicy.pause && next.fps === backgroundPolicy.fps) return;
  backgroundPolicy = next;
  for (const stream of streams.values()) stream.policyChanged();
}

/** "hardware" | "software" forces a decoder kind (benchmarks); anything else lets the browser pick. */
const forcedAccel = (() => {
  if (typeof window === "undefined") return parseAccelMode(null);
  try {
    return parseAccelMode(window.localStorage.getItem("adboard-video-accel"));
  } catch {
    return parseAccelMode(null);
  }
})();

/** Whether the browser reports a hardware H264 decoder (null until asked; perf mode only). */
let hardwareDecoderSupported: boolean | null = null;

// Canvases a picture has been drawn into: before that a canvas is blank, whatever its size.
const painted = new WeakSet<HTMLCanvasElement>();

// One 2D context per canvas, looked up once instead of on every frame.
const contexts = new WeakMap<HTMLCanvasElement, CanvasRenderingContext2D | null>();
function contextOf(canvas: HTMLCanvasElement) {
  let context = contexts.get(canvas);
  if (context === undefined) {
    context = canvas.getContext("2d");
    contexts.set(canvas, context);
  }
  return context;
}

// The size each canvas is shown at, in device pixels, kept current by one observer.
const boxes = new WeakMap<Element, { width: number; height: number }>();
const boxObserver =
  typeof ResizeObserver === "undefined"
    ? null
    : new ResizeObserver((entries) => {
        for (const entry of entries) {
          const device = entry.devicePixelContentBoxSize?.[0];
          const ratio = window.devicePixelRatio || 1;
          const box = device
            ? { width: device.inlineSize, height: device.blockSize }
            : { width: Math.round(entry.contentRect.width * ratio), height: Math.round(entry.contentRect.height * ratio) };
          // A canvas that grew is redrawn at its new size by the next picture. It does not ask for a keyframe:
          // that restarts the phone's encoder for every viewer, and a resize is no reason to.
          boxes.set(entry.target, box);
        }
      });
function boxOf(canvas: HTMLCanvasElement) {
  const box = boxes.get(canvas);
  if (box) return box;
  if (!boxObserver) return null;
  // First sight: measure once now, then the observer keeps it current.
  const ratio = window.devicePixelRatio || 1;
  const measured = { width: Math.round(canvas.clientWidth * ratio), height: Math.round(canvas.clientHeight * ratio) };
  boxes.set(canvas, measured);
  boxObserver.observe(canvas);
  return measured;
}

/** The parts of a status frame the UI shows (the heartbeat repeats it every few seconds). */
function sameStatus(a: VideoStatusMessage | null, b: VideoStatusMessage) {
  return (
    a !== null &&
    a.serial === b.serial &&
    a.stream === b.stream &&
    a.note === b.note &&
    a.backend === b.backend &&
    a.codec === b.codec &&
    a.codecString === b.codecString &&
    a.width === b.width &&
    a.height === b.height &&
    a.framing === b.framing
  );
}

/** Timing samples cost a clock read per message: only with ?perf=1 or localStorage adboard-perf=1. */
const perfTiming = (() => {
  if (typeof window === "undefined") return false;
  try {
    return new URLSearchParams(window.location.search).has("perf") || window.localStorage.getItem("adboard-perf") === "1";
  } catch {
    return false;
  }
})();

const streams = new Map<string, SharedStream>();
const statsBySerial = new Map<string, StreamStats>();
const statsListeners = new Map<string, Set<() => void>>();

function publishStats(serial: string, stats: StreamStats | null) {
  if (stats) statsBySerial.set(serial, stats);
  else statsBySerial.delete(serial);
  statsListeners.get(serial)?.forEach((listener) => listener());
}

class SharedStream {
  readonly views = new Set<VideoView>();
  state: VideoState = { ...IDLE_VIDEO, decodeState: "connecting" };
  private closed = false;
  private lingerTimer: ReturnType<typeof setTimeout> | null = null;
  private retryTimer: ReturnType<typeof setTimeout> | null = null;
  private statsTimer: ReturnType<typeof setInterval> | null = null;
  private socket: WebSocket | null = null;
  private decoder: VideoDecoder | null = null;
  private mse: MseH264Player | null = null;
  private description: Uint8Array | null = null;
  private codecString = "avc1.42E01E";
  /** What the agent sends on this socket. HEVC only after this page asked for it. */
  private codec: VideoCodec = "h264";
  /** HEVC pictures still to come that are older than the phone's screen: all of them are decoded, however many wait. */
  private catchUp = 0;
  /** When they were announced; null once the decoder has worked them off. */
  private catchUpSince: number | null = null;
  private hevcTrouble = createErrorWindow(TROUBLE_LIMIT, TROUBLE_MS);
  /** On this socket: when the first HEVC picture came, since when the agent holds them back, and what was decoded before. */
  private hevcSocket: { firstUnitAt: number | null; heldBackSince: number | null; decodedBefore: number } = { firstUnitAt: null, heldBackSince: null, decodedBefore: 0 };
  private timestampUs = 0;
  private sawKeyframe = false;
  /** Cropped SPS size. A later SPS with different dimensions needs a new decoder. */
  private pictureW = 0;
  private pictureH = 0;
  /** When set, ignore all input until the next SPS+IDR AU recreates the decoder. */
  private waitingForKeyframeConfig = false;
  private lastResetAt = 0;
  // Drop bytes that arrived before Refresh's keyframe. Those P-frames
  // decode against an older IDR and the canvas stays green.
  /** What the current socket has done (accepting video, connect request sent); reset for every new socket. */
  private socketVideo: SocketVideoState = newSocketVideoState();
  private gate = newDecodeGate();
  private lastKeyframeAsk = 0;
  private meter = { t: 0, frames: 0, bytes: 0 };
  private generation = 0;
  readonly perf = newStreamPerf();
  /** The agent's last heartbeat said this socket holds frames back for a keyframe. */
  private agentWaiting: boolean | null = null;
  private backoff = createBackoff();
  /** Heartbeat promised by the agent on this socket, and when anything last arrived. */
  private heartbeatSeconds: number | null = null;
  private lastMessageAt = 0;
  private accel = forcedAccel;
  private decoderErrors = createErrorWindow();
  /**
   * Nothing to show for a while: the agent was told to stop sending pictures and the decoder was freed. The
   * socket stays connected, and its heartbeat is still watched, until the viewer closes or the connection fails.
   */
  private idle = false;
  private idleTimer: ReturnType<typeof setTimeout> | null = null;
  /** What this stream should be doing now (see stream-policy-core). Kept current by `onVisibility`. */
  private mode: StreamMode = "full";
  /** Background rate limiting: when the last picture was painted / the last keyframe was decoded. */
  private lastBackgroundPaintAt = 0;
  private lastSampleAt = 0;
  private sampleTimer: ReturnType<typeof setInterval> | null = null;
  /** After coming back to full speed: watches that a picture really arrives. */
  private recoveryTimer: ReturnType<typeof setTimeout> | null = null;
  private recoveryAsked = false;
  /** When the last unexpected close happened, until a picture shows again (for `lastRecoveryMs`). */
  private closedAt: number | null = null;
  private socketOpenedAt = 0;
  private socketFramesAtOpen = 0;
  /** The next `disconnect` ends a connection that failed, not one this page chose to close. */
  private disconnectIsFailure = false;
  /** Access units seen on the socket, accepted or not (the stall watch needs to know frames are arriving). */
  private auSeen = 0;
  private stall: DecodeStallState = { seen: 0, decoded: 0, since: 0 };
  /** Consecutive stall asks without a picture (the first asks for a keyframe, the next rebuilds the decoder). */
  private stallAsks = 0;
  /** The decoder fell behind and a keyframe is wanted, to be asked for once its queue has drained. */
  private backlogAskPending = false;
  /** When each kind of problem was last reported to the agent (at most one report per kind per 15 s). */
  private reportedAt = new Map<string, number>();
  /** The decoder was rebuilt on this connection (for the close record). */
  private decoderRecovered = false;
  /** Decoder rebuilds in a row that brought no picture (a hung decoder: the next kind is tried). */
  private emptyRebuilds = 0;
  /** The SPS/PPS last seen, to count changes; and the timestamps of keyframes handed to the decoder. */
  private lastParamSets: { sps: Uint8Array; pps: Uint8Array } | null = null;
  private keyTimestamps = new Set<number>();
  /** Since when this stream has been waiting for the agent or its phone before opening a socket. */
  private gateSince: number | null = null;
  /** The agent process the current socket talks to, and when its last status frame arrived. */
  private socketInstance: string | null = null;
  private statusSeen = false;
  lastStatusAt = 0;
  /** Where the picture stops (see video-health-core). */
  private health: HealthTracker | null = null;
  private healthState: VideoHealth = "waiting";
  /** Test faults (perf mode only, `__adboardPerf.fault`): each makes one stage fail the way it has in the field. */
  private faultHiddenViews = new Set<VideoView>();
  private faultHungDecoder: VideoDecoder | null = null;
  private faultDropSocket: WebSocket | null = null;
  // The newest decoded frame, painted once per display refresh.
  private slot = createFrameSlot<VideoFrame>(
    (run) => requestAnimationFrame(run),
    (handle) => cancelAnimationFrame(handle),
    (frame) => this.paintFrame(frame),
  );

  constructor(readonly serial: string) {}

  start() {
    if (!webCodecsSupported() && !mseSupported()) {
      this.setState({ decodeState: "unsupported", error: "H264 decode is not available in this browser" });
      return;
    }
    document.addEventListener("visibilitychange", this.onVisibility);
    this.mode = this.computeMode();
    this.meter = { t: performance.now(), frames: 0, bytes: 0 };
    this.statsTimer = setInterval(this.measure, 500);
    this.connect();
  }

  stop() {
    this.closed = true;
    this.generation += 1;
    if (this.lingerTimer) clearTimeout(this.lingerTimer);
    if (this.retryTimer) clearTimeout(this.retryTimer);
    if (this.idleTimer) clearTimeout(this.idleTimer);
    if (this.statsTimer) clearInterval(this.statsTimer);
    this.stopSampling();
    this.clearRecovery();
    document.removeEventListener("visibilitychange", this.onVisibility);
    this.disconnect("viewer closed");
    publishStats(this.serial, null);
  }

  /** Reconnect from scratch (the Refresh button). Views stay attached. */
  restart() {
    if (this.closed || !this.statsTimer) return;
    if (this.retryTimer) clearTimeout(this.retryTimer);
    if (this.idleTimer) clearTimeout(this.idleTimer);
    this.idleTimer = null;
    this.idle = false;
    this.clearRecovery();
    this.disconnect("refresh requested");
    this.backoff.reset();
    this.setState({ frameSize: null, size: null });
    this.connect();
  }

  addView(view: VideoView) {
    if (this.lingerTimer) {
      clearTimeout(this.lingerTimer);
      this.lingerTimer = null;
    }
    this.views.add(view);
    this.onVisibility(); // a new view can bring an idle stream back
    // A new view would stay blank on a still screen until something moves:
    // copy the picture another view already shows, or ask for a keyframe.
    requestAnimationFrame(() => {
      if (!this.views.has(view)) return;
      const target = view.canvas();
      if (!target || target.width > 0) return;
      for (const other of this.views) {
        const source = other.canvas();
        if (source && source !== target && source.width > 0 && source.height > 0) {
          this.drawInto(target, source, source.width, source.height);
          return;
        }
      }
      // A still phone sends nothing new, and the usual keyframe ask can be throttled right after a
      // connect or a layout switch (Grid on/off): ask again, a few times, until the view has a picture.
      this.fillBlankView(view, 0);
    });
  }

  private fillBlankView(view: VideoView, attempt: number) {
    if (this.closed || !this.views.has(view) || attempt >= 5) return;
    const target = view.canvas();
    if (!target || target.width > 0) return;
    if (this.state.decodeState === "decoding" && !this.idle) this.askKeyframe("blank-view", true);
    setTimeout(() => this.fillBlankView(view, attempt + 1), 1000);
  }

  removeView(view: VideoView) {
    this.views.delete(view);
    if (this.views.size > 0) this.onVisibility(); // the views that remain may all be off screen
    if (this.views.size > 0 || this.lingerTimer) return;
    this.lingerTimer = setTimeout(() => {
      this.lingerTimer = null;
      if (this.views.size > 0) return;
      this.stop();
      if (streams.get(this.serial) === this) streams.delete(this.serial);
    }, LINGER_MS);
  }

  private setState(patch: Partial<VideoState>) {
    const next = { ...this.state, ...patch };
    const keys = Object.keys(patch) as (keyof VideoState)[];
    if (keys.every((key) => next[key] === this.state[key])) return;
    this.state = next;
    for (const view of this.views) view.onState(next);
  }

  private publishSize(width: number, height: number, source: "sps" | "status" | "frame") {
    const next = nextVideoSize(this.state.size, width, height, source);
    if (!next || next === this.state.size) return;
    const prev = this.state.frameSize;
    this.setState({
      size: next,
      frameSize:
        prev && prev.width === next.width && prev.height === next.height
          ? prev
          : { width: next.width, height: next.height },
    });
  }

  private drawInto(canvas: HTMLCanvasElement, source: CanvasImageSource, width: number, height: number) {
    // The canvas keeps the decoded frame's own size, so every decoded pixel
    // (status bar icons included) reaches the screen. A size reported by
    // status or SPS can be smaller; the canvas is then stretched, which blurs
    // small text on a high-density display.
    // A picture-in-picture window can be larger than the canvas on the page.
    const needed = pipActive() ? { width, height } : fittedSize({ width, height }, boxOf(canvas));
    const next = nextCanvasSize(canvas, needed);
    if (canvas.width !== next.width || canvas.height !== next.height) {
      canvas.width = next.width;
      canvas.height = next.height;
    }
    const context = contextOf(canvas);
    if (!context) return;
    // Shrinking a lot with plain bilinear sampling makes small text shimmer.
    context.imageSmoothingQuality = next.width * 2 < width ? "medium" : "low";
    context.drawImage(source, 0, 0, next.width, next.height);
    painted.add(canvas);
  }

  private paint(source: CanvasImageSource, width: number, height: number) {
    if (width <= 0 || height <= 0) return;
    let drawn = false;
    for (const view of this.views) {
      // Nothing to gain from drawing into a canvas nobody can see.
      if ((view.visible && !view.visible()) || this.faultHiddenViews.has(view)) continue;
      const canvas = view.canvas();
      if (canvas) {
        this.drawInto(canvas, source, width, height);
        drawn = true;
      }
    }
    if (drawn) recordPaint(this.perf, performance.now());
  }

  private paintFrame = (frame: VideoFrame) => {
    const width = frame.displayWidth > 0 ? frame.displayWidth : frame.codedWidth;
    const height = frame.displayHeight > 0 ? frame.displayHeight : frame.codedHeight;
    if (width > 0 && height > 0) this.publishSize(width, height, "frame");
    this.paint(frame, width, height); // the frame slot closes it
  };

  /**
   * Test hook (perf mode): break one stage the way it has broken in the field, to watch the health check
   * find and repair it. "unpainted": every view wrongly believes it is off screen. "dropped": the socket's
   * pictures are thrown away. "hung-decoder": the decoder takes frames and never returns a picture.
   */
  injectFault(kind: "unpainted" | "dropped" | "hung-decoder") {
    if (kind === "unpainted") for (const view of this.views) this.faultHiddenViews.add(view);
    else if (kind === "dropped") this.faultDropSocket = this.socket;
    else if (kind === "hung-decoder") this.faultHungDecoder = this.decoder;
  }

  /** Benchmark hook: an input for this phone was sent now. */
  markInput() {
    markInput(this.perf, performance.now());
  }

  private measure = () => {
    const now = performance.now();
    // Transport health: a socket whose agent promised a heartbeat and then went silent is dead (a sleeping
    // laptop, a dropped Wi-Fi link): reconnect instead of waiting. Only the heartbeat counts. Missing pictures
    // are not silence (a still screen and an idle viewer send none), and an idle viewer is still watched.
    if (this.socket && isStale(this.lastMessageAt, now, this.heartbeatSeconds)) {
      this.perf.staleReconnects += 1;
      this.reportProblem("no-heartbeat");
      this.recordClose(0, `no message for ${Math.round((now - this.lastMessageAt) / 1000)} s`, false, "stale");
      this.disconnectIsFailure = true;
      this.reconnect();
    }
    // Video activity, separate from the above: pictures arrive but none shows, so the keyframe the decoder
    // needs never reached it. Ask for one; if that does not help, rebuild the decoder. Never the socket.
    const progress = this.progress();
    if (this.socket && !this.idle && this.mode === "full") {
      if (progress !== this.stall.decoded) this.stallAsks = 0;
      const step = decodeStallStep(this.stall, { seen: this.auSeen, decoded: progress, at: now });
      this.stall = step.state;
      if (step.ask) {
        this.perf.recoveryAsks += 1;
        this.reportProblem("pictures-arrive-none-shown", { stallAsks: this.stallAsks });
        if (stallAction(this.stallAsks) === "rebuild-decoder") this.recoverDecoder();
        else {
          // A stuck MSE element is often just paused or behind: start it before asking the phone for anything.
          if (this.mse) {
            const health = this.mse.health();
            if (this.mse.nudge() !== "nothing") this.perf.mseNudges += 1;
            this.reportProblem("mse-stalled", { mseBefore: health });
          }
          this.askKeyframe("stall", true);
        }
        this.stallAsks += 1;
      }
    } else {
      this.stall = { seen: this.auSeen, decoded: progress, since: now };
    }
    if (this.codec === "hevc" && hevcFails({ now, ...this.hevcSocket, decoded: this.perf.decoded - this.hevcSocket.decodedBefore })) {
      this.withoutHevc("no picture came of it");
      return;
    }
    this.checkHealth(now);
    const sample = this.meter;
    const seconds = Math.max(0.001, (now - sample.t) / 1000);
    const size = this.state.size;
    const next: StreamStats = {
      fps: sample.frames / seconds,
      bitrateKbps: (sample.bytes * 8) / 1000 / seconds,
      width: size?.width ?? 0,
      height: size?.height ?? 0,
      codec: this.codec,
    };
    this.meter = { t: now, frames: 0, bytes: 0 };
    const prev = statsBySerial.get(this.serial);
    if (
      prev &&
      Math.round(prev.fps) === Math.round(next.fps) &&
      Math.round(prev.bitrateKbps) === Math.round(next.bitrateKbps) &&
      prev.width === next.width &&
      prev.height === next.height &&
      prev.codec === next.codec
    ) {
      return;
    }
    publishStats(this.serial, next);
  };

  /**
   * Where does the picture stop, if it does? Separate from the socket's health (above): an open socket with
   * heartbeats can still carry no pictures, and pictures can arrive and not be shown. See video-health-core.
   */
  private checkHealth(now: number) {
    const socketOpen = this.socket !== null && this.socket.readyState === WebSocket.OPEN;
    const counts: HealthCounts = {
      seen: this.auSeen,
      received: this.perf.received,
      decoded: this.progress(),
      painted: this.perf.painted,
      agentSource: this.perf.agentSourceFrames,
      agentSent: this.perf.agentSentFrames,
    };
    this.health = this.health ? observeHealth(this.health, counts, now) : newHealthTracker(now, counts);
    const onScreen = typeof document !== "undefined" && document.visibilityState === "visible" && this.viewsOnScreen(now);
    if (!onScreen) this.onScreenSince = null;
    else if (this.onScreenSince === null) this.onScreenSince = now;
    const health = classifyHealth(this.health, {
      now,
      socketOpen,
      statusSeen: this.statusSeen,
      onScreen,
      onScreenSince: this.onScreenSince ?? undefined,
      idle: this.idle,
    });
    if (health !== this.healthState) {
      const bad = health === "not-rendering" || health === "page-dropping" || health === "agent-holding" || health === "not-decoding";
      if (bad) console.info(`[adboard video] ${this.serial}: ${health} (was ${this.healthState})`);
      this.healthState = health;
      this.perf.health = health;
    }
    const step = decideHealth(this.health, health, now);
    this.health = step.tracker;
    if (step.action === "none") return;
    this.perf.healthRepairs[health] = (this.perf.healthRepairs[health] ?? 0) + 1;
    this.reportProblem(`health-${health}`);
    if (step.action === "repaint") {
      // Pictures are decoded and none reach the canvas: a paint that was scheduled and never ran, or a view
      // that wrongly believes it is off screen. Start the painting over; the next decoded picture is drawn.
      this.slot.clear();
      for (const view of this.views) {
        view.resetVisibility?.();
        this.faultHiddenViews.delete(view);
      }
    } else {
      // The socket is open and its heartbeat fine, but its pictures do not get through: a new socket starts
      // clean on both sides (the agent replays SPS/PPS and a keyframe, the page accepts it at once).
      this.disconnect(`no pictures got through (${health})`);
      this.backoff.reset();
      if (this.retryTimer) clearTimeout(this.retryTimer);
      this.retryTimer = setTimeout(this.connect, 200);
    }
  }

  private lastGeometryCheck = 0;
  private lastOnScreen = true;
  /** When the phone last came on screen (page visible and a view shown), or null while it is not. */
  private onScreenSince: number | null = null;

  /**
   * Is any view of this phone really on the screen? Measured from the canvas itself, at most every 2 s, since
   * a view's own `visible()` comes from an IntersectionObserver that can miss a change (a canvas replaced
   * while an old entry was still queued) and then keeps a visible tile from ever being painted again.
   */
  private viewsOnScreen(now: number): boolean {
    if (typeof window === "undefined") return true;
    if (now - this.lastGeometryCheck < 2000) return this.lastOnScreen;
    this.lastGeometryCheck = now;
    let any = false;
    for (const view of this.views) {
      const canvas = view.canvas();
      if (!canvas || !canvas.isConnected) continue;
      const box = canvas.getBoundingClientRect();
      const shown = box.width > 0 && box.height > 0 && box.bottom > 0 && box.right > 0 && box.top < window.innerHeight && box.left < window.innerWidth;
      if (!shown) continue;
      any = true;
      if (view.visible && !view.visible()) {
        this.perf.healthRepairs.visibility = (this.perf.healthRepairs.visibility ?? 0) + 1;
        view.resetVisibility?.();
      }
    }
    this.lastOnScreen = any;
    return any;
  }

  /** The agent answers again (or is a new process): reconnect now, instead of when this stream's backoff says. */
  linkRecovered(event: LinkEvent, index: number) {
    if (this.closed || !this.statsTimer) return;
    const socket = this.socket;
    if (socket) {
      // A socket is open or opening. After a restart, keep it only if it already talks to the new process.
      if (event !== "restarted") return;
      const instance = agentLinkState().instance;
      if (socket.readyState === WebSocket.OPEN && this.socketInstance === instance) return;
      if (socket.readyState === WebSocket.CONNECTING) return;
      this.disconnect("the agent restarted");
    }
    if (this.retryTimer) clearTimeout(this.retryTimer);
    this.backoff.reset();
    this.perf.linkReconnects += 1;
    this.retryTimer = setTimeout(this.connect, reconnectSpreadMs(index));
  }

  /** The phone list changed: a stream waiting for its phone to be listed may go now. */
  fleetChanged(index: number) {
    if (this.closed || this.socket || this.gateSince === null) return;
    if (deviceReadiness(this.serial) !== "online") return;
    if (this.retryTimer) clearTimeout(this.retryTimer);
    this.retryTimer = setTimeout(this.connect, reconnectSpreadMs(index));
  }

  /**
   * The agent's encoder sends the next keyframe now instead of seconds later. Every ask restarts the phone's
   * encoder, so asks are rationed (`keyframeAskDue`) and counted by reason.
   */
  private askKeyframe(reason: KeyframeReason, force = false) {
    if (this.state.status?.backend !== "scrcpy" && this.codec !== "hevc") return;
    const now = Date.now();
    if (!keyframeAskDue(now, this.lastKeyframeAsk, force)) return;
    this.lastKeyframeAsk = now;
    this.perf.keyframeAsks += 1;
    this.perf.keyframeAsksBy[reason] = (this.perf.keyframeAsksBy[reason] ?? 0) + 1;
    if (this.codec === "hevc") {
      // Only this viewer starts over, so it is asked for on its own socket.
      if (this.socket?.readyState === WebSocket.OPEN) this.socket.send(RESYNC_MESSAGE);
      return;
    }
    void postVideoRefresh([this.serial], reason).catch(() => {});
  }

  /**
   * Every open stream runs at full speed, always. Nothing is paused or thinned for a hidden or unfocused window,
   * a phone app in the background, or a tile out of sight: the agent keeps sending and the page keeps decoding,
   * so there is no keyframe handshake to get wrong when the view comes back. (An idle mode that stopped the
   * agent's pictures was removed because a viewer wrongly judged not visible looked exactly like a frozen stream.)
   */
  private computeMode(): StreamMode {
    return "full";
  }

  private onVisibility = () => {
    if (this.closed) return;
    // Back from the background: timers were throttled, so check the connection and the picture at once.
    if (typeof document !== "undefined" && document.visibilityState === "visible" && this.statsTimer) {
      this.lastGeometryCheck = 0;
      queueMicrotask(this.measure);
    }
    const previous = this.mode;
    const next = this.computeMode();
    this.mode = next;
    // A stream the agent keeps sending in the background (thinned here) is not idle.
    const shown = next === "full" || keepsSocketInBackground(next);
    if (previous !== next) this.modeChanged(previous, next);
    const state = { suspended: this.idle, armed: this.idleTimer !== null };
    switch (onVisibilityChange(state, shown)) {
      case "arm":
        this.idleTimer = setTimeout(() => {
          this.idleTimer = null;
          if (!this.closed && shouldSuspend({ suspended: this.idle, armed: true }, this.mode === "full" || keepsSocketInBackground(this.mode))) this.goIdle();
        }, SUSPEND_GRACE_MS);
        break;
      case "disarm":
        if (this.idleTimer) clearTimeout(this.idleTimer);
        this.idleTimer = null;
        break;
      case "resume":
        this.leaveIdle(next);
        return;
      default:
        break;
    }
    if (next === "full" && this.gate.dropping) this.askKeyframe("view-change");
  };

  /** The stream's mode changed (the window hid or showed, a view moved, or the setting changed). */
  private modeChanged(previous: StreamMode, next: StreamMode) {
    if (next === "sample-keyframes") this.startSampling();
    else this.stopSampling();
    if (keepsSocketInBackground(next)) {
      // Nothing shows while thinned: do not keep a queued picture around.
      this.slot.clear();
      this.lastBackgroundPaintAt = 0;
      this.lastSampleAt = 0;
    }
    if (next === "full" && previous !== "full") {
      // Back at full speed (Alt-Tab back, the tile scrolled in): the decoder may have missed frames,
      // so wait for a keyframe (and ask for one), then check that a picture really arrives.
      if (needsKeyframeAfter(previous, next) && this.decoder) this.gate.dropping = true;
      if (!this.idle) {
        this.askKeyframe("mode-change", true);
        this.armRecovery();
      }
    }
  }

  /** The background setting changed. */
  policyChanged() {
    this.onVisibility();
  }

  /** 1 FPS in the background: one keyframe a second is enough, so ask for exactly that. */
  private startSampling() {
    if (this.sampleTimer) return;
    this.sampleTimer = setInterval(() => {
      if (this.closed || this.mode !== "sample-keyframes" || !this.socket || !this.socketVideo.acceptVideo) return;
      this.askKeyframe("sample", true);
    }, 1000);
  }

  private stopSampling() {
    if (this.sampleTimer) clearInterval(this.sampleTimer);
    this.sampleTimer = null;
  }

  private clearRecovery() {
    if (this.recoveryTimer) clearTimeout(this.recoveryTimer);
    this.recoveryTimer = null;
  }

  /**
   * Tell the agent what this page saw, so its log (the one people send) shows the browser side of a freeze:
   * every stage's state and the counters. Fire and forget, never more than one report per kind per 15 s.
   */
  private reportProblem(event: string, extra: Record<string, unknown> = {}) {
    const base = agentBaseUrl();
    if (base === null) return;
    const now = Date.now();
    if (now - (this.reportedAt.get(event) ?? 0) < VIDEO_REPORT_EVERY_MS) return;
    this.reportedAt.set(event, now);
    const p = this.perf;
    const body = {
      serial: this.serial,
      event,
      page: typeof location !== "undefined" ? location.pathname : "",
      secureContext: typeof isSecureContext !== "undefined" ? isSecureContext : null,
      browser: typeof navigator !== "undefined" ? navigator.userAgent.slice(0, 140) : "",
      views: this.views.size,
      decodeState: this.state.decodeState,
      pipeline: this.pipelineState(),
      counters: {
        received: p.received,
        decoded: p.decoded,
        painted: p.painted,
        dropped: p.dropped,
        backlogEpisodes: p.backlogEpisodes,
        keyframeAsks: p.keyframeAsks,
        keyframeAsksBy: p.keyframeAsksBy,
        decoderErrors: p.decoderErrors,
        decoderRecoveries: p.decoderRecoveries,
        reconnects: p.reconnects,
        staleReconnects: p.staleReconnects,
        keyframesReceived: p.keyframesReceived,
        keyframesDecoded: p.keyframesDecoded,
        paramSetChanges: p.paramSetChanges,
        paramSetChangesKeptDecoder: p.paramSetChangesKeptDecoder,
        decoderBuilds: p.decoderBuilds,
        agentResets: p.agentResets,
        mseNudges: p.mseNudges,
        sockets: p.sockets,
      },
      lastClose: p.lastClose,
      ...extra,
    };
    const request = agentFetch(`${base}/api/diagnostics/video`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
    });
    void withTimeout(request, 3000).catch(() => {});
  }

  /** Every gate between the socket and the screen, for the perf report: which one is holding the picture back. */
  pipelineState(): VideoPipelineState {
    const now = performance.now();
    const socket = this.socket;
    const socketState = !socket ? "none" : (["connecting", "open", "closing", "closed"][socket.readyState] ?? "unknown");
    return {
      socket: socketState,
      acceptingVideo: this.socketVideo.acceptVideo,
      lastMessageAgoMs: this.lastMessageAt > 0 ? Math.round(now - this.lastMessageAt) : null,
      heartbeatSeconds: this.heartbeatSeconds,
      path: this.mse ? "mse" : webCodecsSupported() ? "webcodecs" : "none",
      codec: this.codec,
      catchUp: this.catchUp,
      decoder: this.decoder ? this.decoder.state : "none",
      decodeQueue: this.decoder ? this.decoder.decodeQueueSize : 0,
      sawKeyframe: this.sawKeyframe,
      waitingForKeyframeConfig: this.waitingForKeyframeConfig,
      hasDescription: this.description !== null,
      gateDropping: this.gate.dropping,
      backlogAskPending: this.backlogAskPending,
      stallAsks: this.stallAsks,
      mode: this.mode,
      idle: this.idle,
      mse: this.mse ? this.mse.health() : null,
      health: this.healthState,
      waitingForAgentMs: this.gateSince === null ? null : Math.round(now - this.gateSince),
      agentInstance: this.socketInstance,
      agentSourceFrames: this.perf.agentSourceFrames,
      agentSentFrames: this.perf.agentSentFrames,
      agentSourceIdleMs: this.perf.agentSourceIdleMs,
      lastDecodedAgoMs: this.perf.lastDecodedAt === null ? null : Math.round(now - this.perf.lastDecodedAt),
      lastPaintedAgoMs: this.perf.lastPaintedAt === null ? null : Math.round(now - this.perf.lastPaintedAt),
      lastFrameAgoMs: this.perf.lastFrameAt === null ? null : Math.round(now - this.perf.lastFrameAt),
    };
  }

  /** What shows a picture is arriving: decoded frames, or samples queued into the MSE player. */
  private progress(): number {
    return this.mse ? this.mse.played : this.perf.decoded;
  }

  /**
   * After returning to full speed: if no picture arrives, ask for a keyframe, then rebuild the decoder. Never the
   * connection: a still screen sends nothing, and a decoder that missed its keyframe is not a dead socket.
   */
  private armRecovery() {
    this.clearRecovery();
    this.recoveryAsked = false;
    let rebuilt = false;
    const before = this.progress();
    const started = performance.now();
    const tick = () => {
      this.recoveryTimer = null;
      if (this.closed || this.mode !== "full" || this.idle) return;
      const step = recoveryStep({
        elapsedMs: performance.now() - started,
        framesSince: this.progress() - before,
        asked: this.recoveryAsked,
        rebuilt,
      });
      if (step === "done") return;
      if (step === "ask-keyframe") {
        this.recoveryAsked = true;
        this.perf.recoveryAsks += 1;
        this.askKeyframe("recover", true);
      } else if (step === "rebuild-decoder") {
        rebuilt = true;
        this.recoverDecoder();
      }
      this.recoveryTimer = setTimeout(tick, 300);
    };
    this.recoveryTimer = setTimeout(tick, 300);
  }

  /** The decoder did not turn a keyframe into a picture: start it over. The socket is not touched. */
  private recoverDecoder() {
    this.perf.decoderRecoveries += 1;
    this.reportProblem("decoder-rebuilt");
    this.decoderRecovered = true;
    if (this.troubleWithHevc("the decoder had to be rebuilt")) return;
    // A decoder that takes frames and never answers (a hung hardware decoder: no error, just nothing) is not
    // helped by another of the same kind. After two empty rebuilds, try the next kind (software).
    this.emptyRebuilds += 1;
    if (!this.mse && this.codec === "h264" && this.emptyRebuilds >= 2) {
      const next = fallbackMode(this.accel);
      if (next !== this.accel) {
        console.warn("[video] the decoder produces nothing; using the software decoder for", this.serial);
        this.accel = next;
        this.perf.decoderFallbacks += 1;
        this.reportProblem("decoder-fallback", { accel: next });
      }
    }
    if (this.mse) {
      this.rebuildMse();
    } else {
      this.waitingForKeyframeConfig = true;
      this.teardownDecoder();
    }
    this.gate = newDecodeGate();
    this.askKeyframe("recover", true);
  }

  /** Nothing to show for a while: stop the pictures and free the decoder. The connection stays open. */
  private goIdle() {
    this.idle = true;
    this.perf.idles += 1;
    this.clearRecovery();
    // The SPS/PPS description is kept: the next keyframe rebuilds the decoder from it.
    this.teardownDecoder();
    this.mse?.close();
    this.mse = null;
    this.sendViewerState(false);
  }

  /** Something shows again: have the agent send pictures (SPS/PPS and a keyframe first) and check they arrive. */
  private leaveIdle(next: StreamMode) {
    this.idle = false;
    this.perf.idleResumes += 1;
    if (!webCodecsSupported() && !this.mse && this.socket) this.mse = this.createMse(this.generation);
    this.sendViewerState(true);
    // An agent that does not know the message kept streaming delta frames, so ask for a keyframe as well.
    this.askKeyframe("resume", true);
    if (next === "full") this.armRecovery();
  }

  /** Tell the agent whether this viewer wants pictures. Heartbeats and pings continue either way. */
  private sendViewerState(active: boolean) {
    const socket = this.socket;
    if (!socket || socket.readyState !== WebSocket.OPEN) return;
    try {
      socket.send(viewerMessage(active));
    } catch {
      // the socket is closing; its close handler takes it from here
    }
  }

  /** Drop the socket and connect again after the backoff delay. */
  private reconnect() {
    if (this.retryTimer) clearTimeout(this.retryTimer);
    this.disconnect();
    this.perf.reconnects += 1;
    this.retryTimer = setTimeout(this.connect, this.backoff.next());
  }

  /** A view scrolled into or out of sight. Coming back needs a fresh keyframe. */
  viewVisibilityChanged() {
    this.onVisibility();
  }

  private teardownDecoder() {
    if (this.decoder) {
      try {
        if (this.decoder.state !== "closed") this.decoder.close();
      } catch {
        // ignore
      }
      this.decoder = null;
    }
    this.keyTimestamps.clear();
    this.slot.clear();
    this.sawKeyframe = false;
  }

  private disconnect(reason = "closed by this page") {
    this.generation += 1;
    this.teardownDecoder();
    this.mse?.close();
    this.mse = null;
    const socket = this.socket;
    this.socket = null;
    if (socket) {
      // Closed by this page on purpose (the viewer closed, a refresh, a replaced connection): not a failure.
      if (this.disconnectIsFailure) this.disconnectIsFailure = false;
      else {
        this.perf.intentionalCloses += 1;
        this.perf.lastIntentionalClose = {
          serial: this.serial,
          reason,
          at: Date.now(),
          openForMs: Math.round(performance.now() - this.socketOpenedAt),
        };
      }
      socket.onopen = socket.onmessage = socket.onclose = socket.onerror = null;
      socket.close();
    }
  }

  /** Note a connection that ended without this page closing it; returns which layer it blames. */
  private recordClose(code: number, reason: string, wasClean: boolean, kindOverride?: CloseKind): CloseKind {
    const now = performance.now();
    const kind = kindOverride ?? closeKind(code);
    const ago = (at: number | null) => (at === null ? null : Math.round(now - at));
    const record: CloseRecord = {
      serial: this.serial,
      code,
      reason,
      wasClean,
      kind,
      initiator: closeInitiator(code, kind),
      intentional: false,
      at: Date.now(),
      openForMs: Math.round(now - this.socketOpenedAt),
      frames: this.perf.received - this.socketFramesAtOpen,
      lastHeartbeatAgoMs: ago(this.perf.lastHeartbeatAt),
      lastFrameAgoMs: ago(this.perf.lastFrameAt),
      decoderRecovered: this.decoderRecovered,
      reconnecting: !this.closed,
    };
    this.decoderRecovered = false;
    this.perf.closes[kind] += 1;
    this.perf.lastClose = record;
    this.perf.retryAttempts += 1;
    this.closedAt = now;
    if (kind !== "normal") {
      console.info(
        `[adboard video] ${this.serial}: ${describeClose(record)} (${record.initiator}) after ${record.openForMs} ms and ${record.frames} frames; ` +
          `last heartbeat ${record.lastHeartbeatAgoMs ?? "never"} ms and last picture ${record.lastFrameAgoMs ?? "never"} ms before; retry ${this.perf.retryAttempts}`,
      );
    }
    return kind;
  }

  /** The first picture after an unexpected close: how long the stream was gone. */
  private noteRecovered() {
    if (this.closedAt === null) return;
    this.perf.lastRecoveryMs = Math.round(performance.now() - this.closedAt);
    this.closedAt = null;
  }

  private markBroken(reason: string) {
    const now = Date.now();
    this.waitingForKeyframeConfig = true;
    this.teardownDecoder();
    // Throttle reset storms (multi-slice / bad AU spam).
    if (now - this.lastResetAt < 500) return;
    this.lastResetAt = now;
    if (!this.closed) this.setState({ decodeState: "waiting", error: reason });
  }

  /** Open this phone's stream again as H.264, which the agent then converts. */
  private withoutHevc(why: string) {
    if (this.closed || hevcRefused.has(this.serial)) return;
    hevcRefused.add(this.serial);
    console.info(`[adboard video] ${this.serial}: HEVC does not work here (${why}); asking for H.264`);
    this.reportProblem("hevc-given-up", { why, codecString: this.codecString });
    this.disconnect(`HEVC given up: ${why}`);
    this.backoff.reset();
    if (this.retryTimer) clearTimeout(this.retryTimer);
    this.retryTimer = setTimeout(this.connect, 50);
  }

  /** Something went wrong with HEVC that can be put right. Too often, and it is given up: true. */
  private troubleWithHevc(why: string): boolean {
    if (this.codec !== "hevc" || !this.hevcTrouble.note(Date.now())) return false;
    this.withoutHevc(`${why}, too often`);
    return true;
  }

  /** The agent changed what it sends (an iPhone whose own stream became ready, or was replaced). */
  private setCodec(codec: VideoCodec) {
    if (this.codec === codec) return;
    this.codec = codec;
    this.teardownDecoder();
    this.description = null;
    this.waitingForKeyframeConfig = false;
    this.lastParamSets = null;
    this.pictureW = this.pictureH = 0;
    this.catchUp = 0;
    this.catchUpSince = null;
    this.gate = newDecodeGate();
    this.hevcSocket = { firstUnitAt: null, heldBackSince: null, decodedBefore: this.perf.decoded };
  }

  /** `desc` null: HEVC in Annex B, whose keyframes carry their own parameter sets. */
  private createDecoder(desc: Uint8Array | null, codec: string) {
    this.teardownDecoder();
    this.perf.decoderBuilds += 1;
    this.waitingForKeyframeConfig = false;
    this.gate = newDecodeGate();
    const decoder = new VideoDecoder({
      output: (frame) => {
        if (this.closed || this.decoder !== decoder || this.faultHungDecoder === decoder) {
          frame.close();
          return;
        }
        this.perf.decoded += 1;
        this.perf.lastDecodedAt = performance.now();
        if (this.keyTimestamps.delete(frame.timestamp)) this.perf.keyframesDecoded += 1;
        this.emptyRebuilds = 0;
        this.noteRecovered();
        this.setState({ decodeState: "decoding", error: null });
        if (this.mode === "throttle-paint") {
          // Hidden window at a reduced rate: every picture had to be decoded, but only about
          // FPS of them are painted.
          const now = performance.now();
          if (!backgroundFrameDue(now - this.lastBackgroundPaintAt, backgroundPolicy.fps)) {
            this.perf.backgroundSkipped += 1;
            frame.close();
            return;
          }
          this.lastBackgroundPaintAt = now;
          this.paintFrame(frame);
          frame.close();
        } else if (document.visibilityState === "hidden") {
          // Animation frames do not run in a hidden page; a picture-in-picture
          // window still shows the stream, so paint it now.
          this.paintFrame(frame);
          frame.close();
        } else if (this.slot.offer(frame)) {
          this.perf.superseded += 1;
        }
      },
      error: (err) => {
        this.perf.decoderErrors += 1;
        console.warn("[video] decoder error", err);
        if (this.decoder === decoder) {
          if (this.codec === "hevc" && err.name === "NotSupportedError") {
            this.withoutHevc(`this browser does not decode ${codec}`);
            return;
          }
          this.noteDecoderError();
          this.markBroken("Recovering decode…");
        }
      },
    });
    decoder.configure({
      codec,
      ...(desc ? { description: desc } : {}),
      optimizeForLatency: true,
      hardwareAcceleration: accelPreference(this.accel),
    });
    this.perf.decoder = this.accel;
    this.decoder = decoder;
    if (desc && perfTiming && hardwareDecoderSupported === null) {
      hardwareDecoderSupported = false;
      void VideoDecoder.isConfigSupported({ codec, description: desc, hardwareAcceleration: "prefer-hardware" })
        .then((result) => {
          hardwareDecoderSupported = result.supported === true;
        })
        .catch(() => {});
    }
  }

  /** A decoder kind that keeps failing is swapped for the software decoder. */
  private noteDecoderError() {
    if (this.codec === "hevc") {
      // The next keyframe may be far away: ask to start over, unless that has not helped.
      if (!this.troubleWithHevc("decoder errors")) this.askKeyframe("recover", true);
      return;
    }
    if (!this.decoderErrors.note(Date.now())) return;
    const next = fallbackMode(this.accel);
    if (next !== this.accel) {
      console.warn("[video] decoder keeps failing; using the software decoder for", this.serial);
      this.accel = next;
      this.decoderErrors.reset();
    }
  }

  /** LAN http:// has no WebCodecs. MSE plays the same Annex-B access units. */
  private createMse(generation: number): MseH264Player {
    this.perf.decoder = "mse";
    return new MseH264Player(
      (source, width, height) => {
        if (generation === this.generation) this.paint(source, width, height);
      },
      (size, source) => {
        if (generation === this.generation) this.publishSize(size.width, size.height, source);
      },
      () => {
        if (generation === this.generation) this.setState({ decodeState: "decoding", error: null });
      },
      (message) => {
        if (generation === this.generation) this.setState({ decodeState: "error", error: message });
      },
      () => {
        if (generation !== this.generation || !this.socket) return;
        this.recoverDecoder();
      },
    );
  }

  private rebuildMse() {
    this.mse?.close();
    this.mse = this.createMse(this.generation);
  }

  private connect = () => {
    if (this.closed) return;
    if (this.retryTimer) clearTimeout(this.retryTimer);
    this.retryTimer = null;
    // Wait for the agent, and for its phone, before knocking: a socket opened while the agent is away or the
    // phone is not listed yet is refused, and its retry then waits 3 to 10 s. The agent watcher calls back
    // (`linkRecovered`) the moment both are there; the timer is only a fallback.
    if (!this.socket) {
      const now = performance.now();
      const waited = this.gateSince === null ? 0 : now - this.gateSince;
      if (!mayConnect(agentLinkState().phase, deviceReadiness(this.serial), waited)) {
        if (this.gateSince === null) this.gateSince = now;
        this.setState({ decodeState: "connecting" });
        this.retryTimer = setTimeout(this.connect, Math.max(250, Math.min(5000, GATE_MAX_WAIT_MS - waited + 50)));
        return;
      }
    }
    this.gateSince = null;
    // One socket per phone: a second worker (a late retry timer, a resume racing a reconnect) closes the old one
    // first instead of leaving it open behind a newer generation.
    if (this.socket) this.disconnect("replaced by a newer connection");
    this.mode = this.computeMode();
    this.lastSampleAt = 0;
    const generation = ++this.generation;
    if (!webCodecsSupported() && !this.idle) this.mse = this.createMse(generation);
    this.setState({ decodeState: "connecting" });
    this.description = null;
    this.waitingForKeyframeConfig = false;
    this.codec = "h264";
    this.catchUp = 0;
    this.catchUpSince = null;
    this.hevcTrouble.reset();
    this.hevcSocket = { firstUnitAt: null, heldBackSince: null, decodedBefore: this.perf.decoded };
    // A new socket owes nothing to the one before it.
    this.socketVideo = newSocketVideoState();
    this.socketInstance = null;
    this.statusSeen = false;
    this.health = null;
    this.perf.agentSourceFrames = null;
    this.perf.agentSentFrames = null;
    this.perf.agentSourceIdleMs = null;
    this.heartbeatSeconds = null;
    this.lastMessageAt = performance.now();
    void Promise.all([agentWsUrl(`/ws/devices/${encodeURIComponent(this.serial)}/video`), hevcRefused.has(this.serial) ? false : hevcDecodable()])
      .then(([url, hevc]) => {
        if (generation === this.generation) this.bindSocket(hevc ? url + HEVC_QUERY : url, generation);
      })
      .catch(() => {
        forgetAgentToken();
        reportAgentTrouble();
        if (generation === this.generation) this.retryTimer = setTimeout(this.connect, this.backoff.next());
      });
  };

  private bindSocket(url: string, generation: number) {
    const socket = new WebSocket(url, agentWsProtocols());
    socket.binaryType = "arraybuffer";
    this.socket = socket;
    this.perf.sockets += 1;
    this.socketOpenedAt = performance.now();
    this.socketFramesAtOpen = this.perf.received;
    const current = () => generation === this.generation && !this.closed;

    socket.onopen = () => {
      if (!current()) return;
      this.setState({ decodeState: "waiting" });
      // A viewer that went idle before this (re)connection must not be sent pictures.
      if (this.idle) this.sendViewerState(false);
    };
    socket.onmessage = (event) => {
      if (!current()) return;
      this.perf.messages += 1;
      this.perf.wireBytes += typeof event.data === "string" ? event.data.length : (event.data as ArrayBuffer).byteLength;
      this.lastMessageAt = performance.now();
      const started = perfTiming ? this.lastMessageAt : 0;
      if (typeof event.data === "string") this.onStatus(event.data);
      else this.onAccessUnit(new Uint8Array(event.data as ArrayBuffer));
      if (perfTiming) recordMessage(this.perf, performance.now() - started);
    };
    socket.onclose = (event) => {
      if (!current()) return;
      // This socket is finished: the retry must not mistake it for a connection still to be replaced.
      this.socket = null;
      // Not ours (we close through `disconnect`, which silences this handler): the agent, a proxy or
      // the network ended it. Say which, so a freeze can be traced to a layer.
      const kind = this.recordClose(event.code, event.reason ?? "", event.wasClean);
      if (kind !== "normal") this.reportProblem("socket-closed");
      this.teardownDecoder();
      this.mse?.close();
      this.mse = null;
      this.description = null;
      this.perf.reconnects += 1;
      // After a restart or a failed connection the agent may be a new process with a new token. When it
      // said why it closed, it is the same process and the token is fine.
      if (shouldForgetToken(kind)) forgetAgentToken();
      // Is the agent itself gone? The watcher checks, and calls every stream back when it answers again.
      if (kind === "transport" || kind === "normal" || kind === "other") reportAgentTrouble();
      this.retryTimer = setTimeout(this.connect, retryDelayMs(event.code, this.backoff.next()));
    };
    socket.onerror = () => socket.close();
  }

  private onStatus(text: string) {
    let msg: VideoStatusMessage;
    try {
      msg = JSON.parse(text) as VideoStatusMessage;
    } catch {
      return;
    }
    if (typeof msg.heartbeat === "number" && msg.heartbeat > 0) {
      this.heartbeatSeconds = msg.heartbeat;
      this.perf.lastHeartbeatAt = performance.now();
    }
    this.statusSeen = true;
    this.lastStatusAt = performance.now();
    if (msg.instance) {
      this.socketInstance = msg.instance;
      reportInstance(msg.instance);
    }
    if (typeof msg.sourceFrames === "number" && typeof msg.sentFrames === "number") {
      this.perf.agentSourceFrames = msg.sourceFrames;
      this.perf.agentSentFrames = msg.sentFrames;
      this.perf.agentSourceIdleMs = typeof msg.sourceIdleMs === "number" ? msg.sourceIdleMs : null;
    }
    // The connection works: the next drop starts from the short retry delay.
    this.backoff.reset();
    this.perf.retryAttempts = 0;
    // The heartbeat repeats the same frame; only a real change reaches the views.
    if (!sameStatus(this.state.status, msg)) {
      this.setState({ status: msg });
    }
    if (typeof msg.waitingForKeyframe === "boolean") this.agentWaiting = msg.waitingForKeyframe;
    // Accept video at once. The agent holds back delta frames after the SPS/PPS and keyframe it replays to a
    // new socket until a fresh keyframe, and asks the phone for that keyframe itself (agent ws.rs): the page
    // does not ask too, so a new socket costs the phone's encoder one restart, not two.
    this.socketVideo = onStatusFrame(this.socketVideo, msg.backend);
    if (msg.resets) this.perf.agentResets = { ...msg.resets };
    if (msg.codec === "hevc" || msg.codec === "h264") this.setCodec(msg.codec);
    if (msg.codecString) this.codecString = msg.codecString;
    if (typeof msg.catchUp === "number") {
      // Whatever the decoder was at, the pictures from here on do not follow it.
      this.catchUp = msg.catchUp;
      this.catchUpSince = msg.catchUp > 0 ? performance.now() : null;
      this.waitingForKeyframeConfig = true;
      this.teardownDecoder();
      this.gate = newDecodeGate();
    }
    if (this.codec === "hevc") {
      // A turned Android phone goes on in the same stream: a new size needs a new decoder at its keyframe.
      if (msg.width && msg.height) {
        if (this.pictureW > 0 && (msg.width !== this.pictureW || msg.height !== this.pictureH)) {
          this.waitingForKeyframeConfig = true;
          this.teardownDecoder();
        }
        this.pictureW = msg.width;
        this.pictureH = msg.height;
      }
      if (msg.waitingForKeyframe === true) this.hevcSocket.heldBackSince ??= performance.now();
      else if (msg.waitingForKeyframe === false) this.hevcSocket.heldBackSince = null;
    }
    if (msg.width && msg.height && msg.width > 0 && msg.height > 0) {
      this.publishSize(msg.width, msg.height, "status");
    }
    if (msg.stream === "idle") {
      this.setState({ decodeState: "idle" });
    } else if (msg.stream === "error") {
      this.setState({ decodeState: "error", error: msg.note || "stream error" });
    } else if ((msg.stream === "starting" || msg.stream === "streaming") && this.state.decodeState !== "decoding") {
      this.setState({ decodeState: "waiting" });
    }
  }

  private onAccessUnit(buf: Uint8Array) {
    if (buf.byteLength > 0) this.auSeen += 1;
    if (!this.socketVideo.acceptVideo || buf.byteLength === 0 || (this.faultDropSocket !== null && this.faultDropSocket === this.socket)) return;
    this.meter.frames += 1;
    this.meter.bytes += buf.byteLength;
    this.perf.received += 1;
    this.perf.bytes += buf.byteLength;
    this.perf.lastFrameAt = performance.now();

    if (this.mse) {
      this.mse.push(buf);
      return;
    }

    // Nothing is shown (hidden page, or every view off screen): skip parsing
    // and decoding. The next keyframe is asked for when a view comes back.
    if (this.decoder && this.mode === "idle") {
      this.gate.dropping = true;
      this.gate.dropped += 1;
      this.perf.dropped += 1;
      return;
    }

    if (this.codec === "hevc") {
      this.onHevcUnit(buf);
      return;
    }

    // Split the frame once; every check below reads the same NAL list.
    const nals = splitAnnexBNals(buf);
    // SPS/PPS often arrive in their own access unit, before the IDR.
    const paramSets = extractSpsPps(nals);
    if (paramSets) {
      const changed = this.lastParamSets !== null && !(sameBytes(this.lastParamSets.sps, paramSets.sps) && sameBytes(this.lastParamSets.pps, paramSets.pps));
      this.lastParamSets = paramSets;
      if (changed) this.perf.paramSetChanges += 1;
      this.codecString = codecStringFromSps(paramSets.sps);
      const dims = spsDimensions(paramSets.sps);
      if (dims && dims.width > 0 && dims.height > 0) {
        this.publishSize(dims.width, dims.height, "sps");
        const sizeChanged =
          this.pictureW > 0 && (dims.width !== this.pictureW || dims.height !== this.pictureH);
        this.pictureW = dims.width;
        this.pictureH = dims.height;
        // The existing decoder keeps the old coded size. Drop it so this
        // access unit's IDR (or the next one) configures the new picture.
        if (sizeChanged) {
          this.waitingForKeyframeConfig = true;
          this.teardownDecoder();
        } else if (changed && this.decoder) {
          // New SPS/PPS at the same size (an encoder restart can send them): the running decoder still decodes
          // with the ones it was configured with. Counted, so a freeze that follows can be traced to it.
          this.perf.paramSetChangesKeptDecoder += 1;
        }
      }
      this.description = buildAvcDecoderConfig(paramSets.sps, paramSets.pps);
    }

    if (!annexBHasVcl(nals)) return;
    const late = this.takeCatchUp();
    // Idle with no decoder (freed, or never needed): the SPS/PPS above is kept for the next keyframe, and
    // nothing is decoded. An agent that has not been told to stop (an older one) is simply not listened to.
    if (this.mode === "idle") {
      this.perf.dropped += 1;
      return;
    }
    const isKey = annexBIsIdr(nals);
    if (isKey) this.perf.keyframesReceived += 1;
    if (this.mode === "sample-keyframes") {
      // 1 FPS in the background: decode a keyframe about once a second and nothing else.
      // Keyframes decode on their own, so the dropped delta frames cost nothing later.
      const now = performance.now();
      if (!isKey || !backgroundFrameDue(now - this.lastSampleAt, backgroundPolicy.fps)) {
        this.perf.dropped += 1;
        return;
      }
      this.lastSampleAt = now;
    }
    // An earlier SPS/PPS AU is enough; the IDR does not have to repeat it.
    if (!this.description) return; // wait for SPS/PPS

    const needNewDecoder =
      this.waitingForKeyframeConfig ||
      !this.decoder ||
      this.decoder.state === "closed" ||
      this.decoder.state === "unconfigured";
    if (needNewDecoder) {
      if (!isKey) return; // wait for SPS+IDR together
      this.createDecoder(this.description, this.codecString);
    }

    if (!this.sawKeyframe && !isKey) return;
    if (isKey) this.sawKeyframe = true;
    this.decode(isKey, () => annexBToAvcc(nals), late);
  }

  /** Is the next picture one that only brings the decoder up to date? Call it once for every picture. */
  private takeCatchUp(): boolean {
    const left = this.catchUp;
    if (left > 0) this.catchUp -= 1;
    const late =
      this.catchUpSince !== null &&
      catchingUp({ left, queue: this.decoder?.decodeQueueSize ?? 0, drained: RESUME_QUEUE, sinceMs: performance.now() - this.catchUpSince });
    if (!late) this.catchUpSince = null;
    return late;
  }

  /** One whole picture as the phone encoded it. It goes to the decoder as it is. */
  private onHevcUnit(buf: Uint8Array) {
    const unit = hevcUnit(splitAnnexBNals(buf).map((nal) => nal.data[0]));
    if (!unit.picture) return;
    this.hevcSocket.firstUnitAt ??= performance.now();
    this.hevcSocket.heldBackSince = null;
    const late = this.takeCatchUp();
    if (this.mode === "idle") {
      this.perf.dropped += 1;
      return;
    }
    if (unit.key) this.perf.keyframesReceived += 1;
    if (this.waitingForKeyframeConfig || !this.decoder || this.decoder.state !== "configured") {
      // The status frame before it named the codec.
      if (!unit.key || !/^h(ev|vc)1\./.test(this.codecString)) return;
      try {
        this.createDecoder(null, this.codecString);
      } catch (error) {
        this.withoutHevc(error instanceof Error ? error.message : `this browser does not decode ${this.codecString}`);
        return;
      }
    }
    if (!this.sawKeyframe && !unit.key) return;
    if (unit.key) this.sawKeyframe = true;
    this.decode(unit.key, () => buf, late);
  }

  /** Give one picture to the decoder. `late`: it is still being brought up to date, so a full queue drops nothing. */
  private decode(isKey: boolean, bytes: () => Uint8Array, late = false) {
    const decoder = this.decoder;
    // Never feed a closed/broken decoder.
    if (!decoder || decoder.state !== "configured") return;

    // Back-pressure: a decoder that can't keep up (or a hidden page) drops
    // frames until a keyframe instead of queueing them without bound.
    const verdict = late ? "decode" : admitFrame(this.gate, {
      isKey,
      queueSize: decoder.decodeQueueSize,
      hidden: false, // an idle stream never gets here: it was dropped before parsing
    });
    recordQueue(this.perf, decoder.decodeQueueSize);
    if (verdict === "drop-ask-keyframe") {
      this.perf.backlogEpisodes += 1;
      this.reportProblem("decode-backlog", { decodeQueue: decoder.decodeQueueSize });
      if (this.troubleWithHevc("the decoder cannot keep up")) return;
      this.backlogAskPending = true;
    }
    // Ask only once the backlog has drained: a keyframe asked for while the decoder is still behind arrives into a
    // full queue and is dropped too, which made the picture update only once per ask.
    if (this.backlogAskPending && decoder.decodeQueueSize < RESUME_QUEUE) {
      this.backlogAskPending = false;
      this.askKeyframe("decode-backlog", true);
    }
    if (verdict !== "decode") {
      this.perf.dropped += 1;
      return;
    }

    const data = bytes();
    if (data.byteLength === 0) return;
    try {
      decoder.decode(new EncodedVideoChunk({ type: isKey ? "key" : "delta", timestamp: this.timestampUs, data }));
      if (isKey) {
        this.keyTimestamps.add(this.timestampUs);
        // A decoder that never answers must not grow this without bound.
        if (this.keyTimestamps.size > 64) this.keyTimestamps.delete(this.keyTimestamps.values().next().value as number);
      }
      this.timestampUs += 100_000;
      this.perf.submitted += 1;
    } catch (err) {
      console.warn("[video] decode() threw", err);
      this.noteDecoderError();
      this.markBroken("Recovering decode…");
    }
  }
}

/**
 * Show `serial`'s live screen in `view`. Returns the unsubscribe. The stream
 * starts with the first view and stops shortly after the last one leaves.
 */
let linkWired = false;

/** Listen to the agent watcher once: every stream reconnects at once when the agent is back. */
function wireAgentLink() {
  if (linkWired) return;
  linkWired = true;
  startAgentLink();
  onAgentLink((event) => {
    if (event === "down") return;
    let index = 0;
    for (const stream of streams.values()) stream.linkRecovered(event, index++);
  });
  onFleetStatuses(() => {
    let index = 0;
    for (const stream of streams.values()) stream.fleetChanged(index++);
  });
  registerStreamCensus(() => {
    const since = agentLinkState().since;
    let connected = 0;
    for (const stream of streams.values()) if (stream.lastStatusAt >= since) connected += 1;
    return { wanted: streams.size, connectedSinceUp: connected };
  });
}

export function subscribeVideo(serial: string, view: VideoView): () => void {
  // "" is same-origin (packaged UI). Only null means the in-browser mock.
  if (agentBaseUrl() === null) return () => {};
  wireAgentLink();
  let stream = streams.get(serial);
  if (!stream) {
    stream = new SharedStream(serial);
    streams.set(serial, stream);
    stream.addView(view);
    stream.start();
  } else {
    stream.addView(view);
  }
  const owner = stream;
  return () => owner.removeView(view);
}

/** A view of `serial` moved in or out of sight (its `visible()` changed). */
export function notifyVideoVisibility(serial: string) {
  streams.get(serial)?.viewVisibilityChanged();
}

/** The largest picture of a phone on screen now, for whoever needs to see what the person sees. */
export function videoCanvas(serial: string): HTMLCanvasElement | null {
  let largest: HTMLCanvasElement | null = null;
  for (const view of streams.get(serial)?.views ?? []) {
    if (view.visible && !view.visible()) continue;
    const canvas = view.canvas();
    if (canvas && painted.has(canvas) && canvas.width > (largest?.width ?? 0)) largest = canvas;
  }
  return largest;
}

export function videoState(serial: string): VideoState {
  return streams.get(serial)?.state ?? IDLE_VIDEO;
}

/** Reconnect `serial`'s stream (all of its views). */
export function restartVideo(serial: string) {
  streams.get(serial)?.restart();
}

/** Where each stream's picture can be held back, from the socket to the screen (see `pipelineState`). */
export interface VideoPipelineState {
  /** The video WebSocket: "none" between a close and the next connect. */
  socket: string;
  /** False only until the socket's first status frame; every picture is ignored meanwhile. */
  acceptingVideo: boolean;
  lastMessageAgoMs: number | null;
  heartbeatSeconds: number | null;
  path: "webcodecs" | "mse" | "none";
  codec: "h264" | "hevc";
  /** HEVC pictures still to come that only lead up to the current one. */
  catchUp: number;
  /** WebCodecs decoder state: "configured", "unconfigured", "closed", or "none". */
  decoder: string;
  decodeQueue: number;
  sawKeyframe: boolean;
  waitingForKeyframeConfig: boolean;
  hasDescription: boolean;
  /** Dropping frames until a keyframe because the decoder fell behind. */
  gateDropping: boolean;
  backlogAskPending: boolean;
  stallAsks: number;
  mode: StreamMode;
  idle: boolean;
  /** The hidden video element of the MSE path (LAN http:// pages), or null on WebCodecs. */
  mse: MsePlaybackHealth | null;
  /** Where the picture stops (video-health-core), independent of the socket. */
  health: VideoHealth;
  /** Waiting for the agent or the phone before opening a socket (ms), or null. */
  waitingForAgentMs: number | null;
  agentInstance: string | null;
  agentSourceFrames: number | null;
  agentSentFrames: number | null;
  agentSourceIdleMs: number | null;
  lastFrameAgoMs: number | null;
  lastDecodedAgoMs: number | null;
  lastPaintedAgoMs: number | null;
}

export interface VideoPerfReport {
  streams: Record<string, StreamPerfSnapshot & { views: number; state: VideoDecodeState; pipeline: VideoPipelineState }>;
  /** Streams and stats listeners still held (leak check: 0 after every view left). */
  liveStreams: number;
  statsListeners: number;
  /** The browser says it has a hardware H264 decoder (null: not asked yet). */
  hardwareDecoderSupported: boolean | null;
}

/** Counters of every live stream (benchmarks, Display info). */
export function videoPerfReport(): VideoPerfReport {
  const out: VideoPerfReport["streams"] = {};
  for (const [serial, stream] of streams) {
    out[serial] = {
      ...snapshotPerf(stream.perf),
      views: stream.views.size,
      state: stream.state.decodeState,
      pipeline: stream.pipelineState(),
    };
  }
  let listeners = 0;
  for (const set of statsListeners.values()) listeners += set.size;
  return { streams: out, liveStreams: streams.size, statsListeners: listeners, hardwareDecoderSupported };
}

if (perfTiming) {
  (window as unknown as { __adboardPerf?: unknown }).__adboardPerf = {
    snapshot: videoPerfReport,
    markInput: (serial: string) => streams.get(serial)?.markInput(),
    fault: (serial: string, kind: "unpainted" | "dropped" | "hung-decoder") => streams.get(serial)?.injectFault(kind),
    renders: renderCountsSnapshot,
  };
}

function subscribeStats(serial: string, listener: () => void) {
  let set = statsListeners.get(serial);
  if (!set) {
    set = new Set();
    statsListeners.set(serial, set);
  }
  set.add(listener);
  return () => {
    set.delete(listener);
    if (set.size === 0 && statsListeners.get(serial) === set) statsListeners.delete(serial);
  };
}

/**
 * Live fps / bitrate / size of `serial`'s stream, re-rendering only the
 * component that shows them. Does not start a stream; null while none runs.
 */
export function useVideoStats(serial: string | null | undefined): StreamStats | null {
  const subscribe = useCallback(
    (listener: () => void) => (serial ? subscribeStats(serial, listener) : () => {}),
    [serial],
  );
  return useSyncExternalStore(
    subscribe,
    () => (serial ? statsBySerial.get(serial) ?? null : null),
    () => null,
  );
}

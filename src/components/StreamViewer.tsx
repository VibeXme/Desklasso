import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type CSSProperties,
  type FormEvent,
  type ReactNode,
  type MouseEvent as ReactMouseEvent,
  type PointerEvent as ReactPointerEvent,
  type WheelEvent as ReactWheelEvent,
} from "react";
import { Channel, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { LogicalSize, getCurrentWindow } from "@tauri-apps/api/window";
import { getVersion, onBackButtonPress } from "@tauri-apps/api/app";
import {
  Camera,
  Circle,
  ChevronDown,
  Crosshair,
  Ellipsis,
  Gamepad2,
  Gauge,
  Command,
  Eye,
  Keyboard,
  ArrowDownUp,
  ClipboardPaste,
  LogOut,
  Maximize,
  MessageCircle,
  Mic,
  MicOff,
  Monitor,
  Minimize,
  MousePointer2,
  MousePointerClick,
  Pencil,
  PictureInPicture2,
  RefreshCw,
  RotateCw,
  Settings,
  SlidersHorizontal,
  Square,
  Volume2,
} from "lucide-react";
import { ALL_SCREENS, isAllScreens, nextScreen, parseHostScreens, screenLabel, type HostScreens } from "../lib/hostScreens";
import { onePerMonitor, pointIn, unturn, unturnMotion, type Edges, type Piece } from "../lib/picture";
import { MOUSE_SPEEDS, MotionSender, RelativeMotion, countsPerUnit, lockPointer, readMouseSpeed, type LockKind } from "../lib/rawMouse";
import { cornerRadius } from "../lib/videoHoles";
import {
  characterToCode,
  extractModifierMask,
  keyboardCodeToAtScancode,
} from "../config/scancodes";
import {
  connectionPathLabel,
  connectionPathWhy,
  type ConnectionPath,
  type ParsecTelemetryPayload,
  type RemoteInputPayload,
  type ResolutionOption,
} from "../types";
import { FramePresenter } from "../lib/framePresenter";
import { DecoderHealth } from "../lib/decodeHealth";
import { buildDiagnosticsReport, codecFromPipeline, totalDelay } from "../lib/diagnostics";
import { DiagnosticsButtons } from "./DiagnosticsButtons";
import { PANEL_TABS, StatsStrip, type PanelTab } from "./StatsStrip";
import type { StreamHealth } from "../lib/streamHealth";
import { useStreamHealth } from "../lib/useStreamHealth";
import { sessionReport } from "../lib/streamHealth";
import { measureRefreshHz } from "../lib/displayRefresh";
import { MAX_STREAM_BITRATE_MBPS } from "../config/defaults";
import { openMenu, type MenuEntry } from "./ContextMenu";
import { TouchGamepad } from "./TouchGamepad";
import { VmaXLogo } from "./VmaXLogo";
import { ControllerEditor } from "./ControllerEditor";
import { ShortcutKeys } from "./ShortcutKeys";
import { useTouchFirst } from "./useTouchFirst";
import {
  loadControllerLayout,
  saveControllerLayout as storeControllerLayout,
  type ControllerLayout,
} from "../config/touchController";
import { hevcSequence, type VideoSize } from "../config/hevc";
import { useDesktopTouch, type StreamPoint } from "./useDesktopTouch";

import { toBase64, type Social } from "../lib/useSocial";
import { onlyWatches } from "../lib/social";
import { FPS_PICKS, loadProfiles, profileFor, storeProfiles, type GameProfile, type GameProfiles } from "../lib/gameProfiles";
import { DrawLayer } from "./DrawLayer";
import { usePen } from "./usePen";
import type { GameOverlayControl } from "../lib/gameOverlay";
import type { StreamTools } from "../lib/useStreamTools";
import type { VoiceRoom } from "../lib/useVoiceRoom";
import { personName } from "../lib/social";
import { roomName } from "../lib/voiceRoom";
import { VoiceNumbers } from "./VoiceParts";
import { SocialPanel } from "./SocialPanel";

interface StreamViewerProps {
  connected: boolean;
  relayed: boolean;
  connectionPath?: ConnectionPath | null;
  relayReason?: string | null;
  /** What becomes of marking packets; null while it is off. */
  qos?: string | null;
  activePeerAddr?: string | null;
  resolution: ResolutionOption;
  pingMs: number;
  packetLossPct?: number;
  videoPacketsReceived: number;
  droppedFrames: number;
  /** Asked for since the stream started. */
  keyframeRequests: number;
  fecRecoveredShards: number;
  udpReceiveRingDrops: number;
  udpMissingDataPackets: number;
  networkBitrateMbps?: number | null;
  /** The bitrate the host is aiming for, in bits per second; 0 when the host doesn't say. */
  hostTargetBps?: number;
  hardwareCursor?: boolean;
  nativeFps: number;
  viewerSharpness: number;
  showTelemetryPill: boolean;
  controllerOpacity: number;
  controllerSize: number;
  settingsOpen: boolean;
  /** The picture plays in the corner while other pages of Desklasso are open. */
  mini: boolean;
  onMini: (mini: boolean) => void;
  /** The mouse and keyboard belong to something else in Desklasso right now, like a menu. */
  held: boolean;
  /** The stream's loudness here, in percent. */
  volume: number;
  onVolume: (percent: number) => void;
  onShortcuts: () => void;
  fullscreen?: boolean;
  onToggleFullscreen?: () => void;
  /** Monitors the window covers, in the window's own pixels. Empty while it covers one at most. */
  monitors?: readonly Edges[];
  /** Spreads the window over this many monitors; 0 puts it back. */
  onSpan?: (monitors: number) => void;
  /** Complete frames received since the session started. */
  videoFramesReceived: number;
  windowModeError?: string | null;
  onOpenSettings: () => void;
  onDisconnect: () => void;
  /** Six digits the host sees too, while it decides. */
  pairingPin: string | null;
  /** Chat, files and voice, once the host can do them. */
  social: Social;
  gameOverlay: GameOverlayControl;
  tools: StreamTools;
  /** The voice chat that goes on beside the stream. */
  voice: VoiceRoom;
  onNotice: (text: string) => void;
}

/** One-tap bitrate caps in the stream panel. The last one means "whatever the host allows". */
const BITRATE_PICKS = [5, 10, 20, 40, MAX_STREAM_BITRATE_MBPS];

const CHECKING: StreamHealth = { level: "good", label: "Checking", text: "Checking the stream…", fix: "" };

const RESOLUTION_DIMENSIONS: Record<
  ResolutionOption,
  { width: number; height: number }
> = {
  // Only a pre-decode fallback: once the first frame arrives the real size comes
  // from the decoder, so "native" needs no host query here.
  native: { width: 1920, height: 1080 },
  "720p": { width: 1280, height: 720 },
  "1080p": { width: 1920, height: 1080 },
  "1440p": { width: 2560, height: 1440 },
  "4K": { width: 3840, height: 2160 },
};

const KEYFRAME_REQUEST_COOLDOWN_MS = 200;
/**
 * `latencyMode` is part of WebCodecs, but not every bundled TypeScript DOM
 * library knows it yet. Widening the config type locally keeps the hint while
 * the runtime ignores it on decoders that do not support it.
 */
type DecoderConfigWithLatency = VideoDecoderConfig & {
  latencyMode?: "quality" | "realtime";
};
const HEADER_SIZE_BYTES = 16;
const CODEC_HEVC = 1;
const CODEC_H264 = 2;
const CODEC_HEVC_MAIN10 = 3;
const CODEC_HEVC_444 = 4;
const CODEC_AV1 = 5;
const isHevc = (codec: number) => codec === CODEC_HEVC || codec === CODEC_HEVC_MAIN10 || codec === CODEC_HEVC_444;
// Ordered by preference; older phones and GPUs only answer to a subset of
// these profile/level strings, so the probe walks the whole list.
const HEVC_444_CANDIDATES = ["hev1.4.10.L123.9E.08", "hev1.4.10.L153.9E.08"];
const HEVC_MAIN10_CANDIDATE_STRINGS = [
  "hev1.2.4.L120.B0",
  "hvc1.2.4.L120.B0",
  "hev1.2.4.L123.B0",
];

const HEVC_CANDIDATE_STRINGS = [
  "hev1.1.6.L120.90",
  "hvc1.1.6.L120.90",
  "hvc1.1.6.L93.B0",
  "hev1.1.6.L93.B0",
];
const H264_CANDIDATE_STRINGS = [
  "avc1.64002A",
  "avc1.4D401F",
  "avc1.42E01E",
  "avc1.42001E",
];
// AV1 Main profile. Level 4.0 covers 1080p60 and 5.0 the 4K tier; the probe
// walks the list because decoders advertise only the levels they can hold.
const AV1_CANDIDATE_STRINGS = ["av01.0.08M.08", "av01.0.12M.08", "av01.0.04M.08"];
const KEYBOARD_SENTINEL = "\u200b";
let remoteTapId = 0;
let nextKeyboardCaptureId = 0;

function hasTauriRuntime(): boolean {
  return (
    typeof window !== "undefined" &&
    ("__TAURI_INTERNALS__" in window || "__TAURI__" in window)
  );
}

/**
 * AV1 is only negotiated when a *hardware* decoder can hold it: software AV1
 * at 1080p60 costs far more CPU than the HEVC hardware path it would replace,
 * which is the opposite of the point. `powerEfficient` is the platform's own
 * "this runs on a dedicated decode block" answer.
 */
async function av1HardwareDecodeAvailable(): Promise<boolean> {
  const capabilities = navigator.mediaCapabilities;
  if (!capabilities || typeof capabilities.decodingInfo !== "function") return false;
  try {
    const info = await capabilities.decodingInfo({
      type: "file",
      video: {
        contentType: 'video/mp4; codecs="av01.0.08M.08"',
        width: 1920,
        height: 1080,
        bitrate: 20_000_000,
        framerate: 60,
      },
    });
    return info.supported && info.powerEfficient;
  } catch {
    return false;
  }
}

// On Linux the WebView decodes through GStreamer, whose H.264/H.265 plugins most distros leave out.
const LINUX_DESKTOP = /linux/i.test(typeof navigator !== "undefined" ? navigator.userAgent : "")
  && !/android/i.test(typeof navigator !== "undefined" ? navigator.userAgent : "");
const NO_DECODER_NOTICE = LINUX_DESKTOP
  ? "No video decoder found. Install the GStreamer plugins (Arch: gst-libav gst-plugins-good gst-plugins-bad gst-plugin-va gst-plugin-gtk; Ubuntu/Debian: gstreamer1.0-libav gstreamer1.0-plugins-bad gstreamer1.0-gtk3), then reconnect."
  : "This WebView has no video decoder. Update the system WebView to connect.";

async function probeDecoder(candidates: string[]): Promise<VideoDecoderConfig | null> {
  if (typeof VideoDecoder === "undefined") {
    return null;
  }
  // Some WebViews expose VideoDecoder without isConfigSupported. Assume the
  // best candidate works and let configure() or the error callback decide.
  if (typeof VideoDecoder.isConfigSupported !== "function") {
    return candidates.length > 0
      ? ({ codec: candidates[0], optimizeForLatency: true, latencyMode: "realtime" } as DecoderConfigWithLatency)
      : null;
  }
  // Hardware first, then default preference, then the bare config: older
  // WebKit builds reject config members they do not know instead of ignoring
  // them, which made the whole probe fail on those devices.
  //
  // `latencyMode: "realtime"` tells the decoder not to build a reorder buffer.
  // It is the documented hint for interactive streaming and the single most
  // effective decoder-side setting for glass-to-glass latency; decoders that
  // do not know it are covered by the bare variant below.
  const variants: Array<Partial<DecoderConfigWithLatency>> = [
    { hardwareAcceleration: "prefer-hardware", optimizeForLatency: true, latencyMode: "realtime" },
    { hardwareAcceleration: "no-preference", optimizeForLatency: true, latencyMode: "realtime" },
    { hardwareAcceleration: "prefer-hardware", optimizeForLatency: true },
    {},
  ];
  for (const variant of variants) {
    for (const codec of candidates) {
      try {
        const config = { codec, ...variant };
        if ((await VideoDecoder.isConfigSupported(config)).supported) return config;
      } catch {
        // Try next codec profile candidate.
      }
    }
  }
  return null;
}

function normalizeBinaryFrame(payload: unknown): Uint8Array | null {
  if (payload instanceof Uint8Array) {
    return payload;
  }
  if (payload instanceof ArrayBuffer) {
    return new Uint8Array(payload);
  }
  if (Array.isArray(payload)) {
    return Uint8Array.from(payload);
  }
  return null;
}

let inputTransitions: Promise<void> = Promise.resolve();

/** `inOrder` waits for the keys and buttons before it, as a position just before a click must, and for `after`. */
function dispatchRemoteInput(input: RemoteInputPayload, inOrder = input.kind === "key" || input.kind === "mouse_button", after?: Promise<void>) {
  if (!hasTauriRuntime()) {
    return Promise.resolve();
  }
  const send = () => invoke<void>("send_input_event", { input }).catch(() => {});
  if (inOrder) {
    inputTransitions = inputTransitions.then(() => after).then(send);
    return inputTransitions;
  }
  return send();
}

function isLocalSystemKey(event: KeyboardEvent) {
  return (
    event.metaKey ||
    event.key === "Meta" ||
    event.code === "MetaLeft" ||
    event.code === "MetaRight" ||
    (event.code === "Tab" && event.altKey)
  );
}

// Games poll the keyboard once a frame and miss a press and release sent together.
const KEY_PRESS_MS = 40;
const RELEASE_KEYS = { KeyQ: "Q", KeyX: "X", F10: "F10", F11: "F11", F12: "F12" };
type ReleaseKey = keyof typeof RELEASE_KEYS;

function savedReleaseKey(): ReleaseKey {
  const key = localStorage.getItem("vmax.keyboard-release-key");
  return key && Object.prototype.hasOwnProperty.call(RELEASE_KEYS, key)
    ? (key as ReleaseKey)
    : "F12";
}

/** Where each host screen goes on the canvas while every monitor shows one. */
const piecesOf = new WeakMap<HTMLCanvasElement, Piece[]>();
const turnOf = (canvas: HTMLCanvasElement) => Number(canvas.dataset.turn) || 0;

function getVideoBounds(canvas: HTMLCanvasElement) {
  const rect = canvas.getBoundingClientRect();
  if (rect.width <= 0 || rect.height <= 0 || canvas.width <= 0 || canvas.height <= 0) {
    return null;
  }

  const containerAspect = rect.width / rect.height;
  const videoAspect = turnOf(canvas) % 2 ? canvas.height / canvas.width : canvas.width / canvas.height;

  let drawWidth = rect.width;
  let drawHeight = rect.height;
  let offsetX = 0;
  let offsetY = 0;

  if (canvas.dataset.pictureFit === "stretch" || piecesOf.has(canvas)) {
    // The picture covers the whole canvas.
  } else if (containerAspect > videoAspect) {
    drawWidth = rect.height * videoAspect;
    offsetX = (rect.width - drawWidth) / 2;
  } else {
    drawHeight = rect.width / videoAspect;
    offsetY = (rect.height - drawHeight) / 2;
  }

  return { x: offsetX, y: offsetY, width: drawWidth, height: drawHeight, rect };
}

/** Shrinks the window along its black bars, so it takes the shape of the host's screen. */
async function matchWindowToPicture(canvas: HTMLCanvasElement) {
  const appWindow = getCurrentWindow();
  if (await appWindow.isMaximized()) {
    await appWindow.unmaximize();
    await new Promise((resolve) => window.setTimeout(resolve, 200));
  }
  const rect = canvas.getBoundingClientRect();
  if (rect.height <= 0 || canvas.height <= 0) return;
  const aspect = turnOf(canvas) % 2 ? canvas.height / canvas.width : canvas.width / canvas.height;
  const width = Math.min(rect.width, rect.height * aspect);
  await appWindow.setSize(new LogicalSize(
    Math.round(window.innerWidth - rect.width + width),
    Math.round(window.innerHeight - rect.height + width / aspect),
  ));
}

function mapCanvasPointerNormalized(
  canvas: HTMLCanvasElement,
  clientX: number,
  clientY: number,
  clamp = false,
): StreamPoint | null {
  const bounds = getVideoBounds(canvas);
  if (!bounds) return null;
  const pieces = piecesOf.get(canvas);
  if (pieces) return pointIn(pieces, clientX - bounds.rect.left, clientY - bounds.rect.top, clamp);
  const xNorm = (clientX - bounds.rect.left - bounds.x) / bounds.width;
  const yNorm = (clientY - bounds.rect.top - bounds.y) / bounds.height;
  if (!clamp && (xNorm < 0 || xNorm > 1 || yNorm < 0 || yNorm > 1)) return null;
  return unturn({ xNorm: Math.min(1, Math.max(0, xNorm)), yNorm: Math.min(1, Math.max(0, yNorm)) }, turnOf(canvas));
}

/** A quick action in the stream panel. */
interface Action { label: string; short: string; icon: ReactNode; pressed?: boolean; disabled?: boolean; run: () => void }


const NO_MONITORS: readonly Edges[] = [];

export function StreamViewer({
  connected,
  relayed,
  connectionPath,
  relayReason,
  qos,
  activePeerAddr,
  resolution,
  pingMs,
  packetLossPct,
  videoPacketsReceived,
  droppedFrames,
  keyframeRequests,
  fecRecoveredShards,
  videoFramesReceived,
  udpReceiveRingDrops,
  pairingPin,
  udpMissingDataPackets,
  networkBitrateMbps,
  hostTargetBps,
  hardwareCursor = true,
  nativeFps,
  viewerSharpness,
  showTelemetryPill,
  controllerOpacity,
  controllerSize,
  settingsOpen,
  mini,
  onMini,
  held,
  volume,
  onVolume,
  onShortcuts,
  fullscreen,
  onToggleFullscreen,
  monitors = NO_MONITORS,
  onSpan,
  windowModeError,
  onOpenSettings,
  onDisconnect,
  social,
  gameOverlay,
  tools,
  voice,
  onNotice,
}: StreamViewerProps) {
  const sharpnessRef = useRef(viewerSharpness / 100);
  sharpnessRef.current = viewerSharpness / 100;
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const fallbackCanvasRef = useRef<HTMLCanvasElement | null>(null);
  const touchCursorRef = useRef<HTMLDivElement>(null);
  const lastTouchPoint = useRef<StreamPoint | null>(null);
  const keyboardRef = useRef<HTMLTextAreaElement>(null);
  const touchAvailable = navigator.maxTouchPoints > 0;
  // Phones and tablets get the touch toolbar; a touch-screen PC keeps the desktop controls.
  const touchFirst = useTouchFirst();
  const [overlayVisible, setOverlayVisible] = useState(false);
  const [pictureFit, setPictureFit] = useState(() => localStorage.getItem("vmax.picture-fit") === "stretch" ? "stretch" : "fit");
  const [windowSizeError, setWindowSizeError] = useState(false);
  const [captureFps, setCaptureFps] = useState<number | null>(null);
  const [dropsPerSecond, setDropsPerSecond] = useState(0);
  const [decoderDropsPerSecond, setDecoderDropsPerSecond] = useState<number | null>(null);
  const watchdogNetwork = useRef({ received: videoPacketsReceived, pingMs, path: connectionPathLabel(connectionPath, relayed) });
  watchdogNetwork.current = { received: videoPacketsReceived, pingMs, path: connectionPathLabel(connectionPath, relayed) };
  // RFC 3550-style smoothed jitter over successive RTT samples (pingMs changes per telemetry tick).
  const [jitterMs, setJitterMs] = useState(0);
  const prevPingMs = useRef<number | null>(null);
  useEffect(() => {
    if (pingMs <= 0) {
      prevPingMs.current = null;
      setJitterMs(0);
      return;
    }
    const prev = prevPingMs.current;
    prevPingMs.current = pingMs;
    if (prev !== null) setJitterMs((j) => j + (Math.abs(pingMs - prev) - j) / 8);
  }, [pingMs]);
  const droppedFramesRef = useRef(droppedFrames);
  droppedFramesRef.current = droppedFrames;
  const keyframeRequestsRef = useRef(keyframeRequests);
  keyframeRequestsRef.current = keyframeRequests;
  const [keyframesPerMinute, setKeyframesPerMinute] = useState(0);
  useEffect(() => {
    if (!hasTauriRuntime() || !connected) return;
    const capture = listen<number>("vmax://host-capture-fps", ({ payload }) => setCaptureFps(payload));
    let decoderDrops: number | null = null;
    let previousDecoderDrops: number | null = null;
    const drops = listen<number>("vmax://decoder-queue-drops", ({ payload }) => {
      decoderDrops = payload;
    });
    let previous = droppedFramesRef.current;
    let sampledAt = performance.now();
    const asked = [keyframeRequestsRef.current];
    const timer = window.setInterval(() => {
      const now = performance.now();
      const current = droppedFramesRef.current;
      const samplesPerSecond = 1000 / Math.max(1, now - sampledAt);
      setDropsPerSecond(Math.round(Math.max(0, current - previous) * samplesPerSecond));
      if (decoderDrops !== null && previousDecoderDrops !== null) {
        setDecoderDropsPerSecond(Math.round(Math.max(0, decoderDrops - previousDecoderDrops) * samplesPerSecond));
      }
      asked.push(keyframeRequestsRef.current);
      if (asked.length > 61) asked.shift();
      setKeyframesPerMinute(Math.max(0, asked[asked.length - 1] - asked[0]));
      previousDecoderDrops = decoderDrops;
      previous = current;
      sampledAt = now;
    }, 1000);
    return () => {
      window.clearInterval(timer);
      void capture.then((unlisten) => unlisten()).catch(() => {});
      void drops.then((unlisten) => unlisten()).catch(() => {});
    };
  }, [connected]);
  const [hostEncodeMs, setHostEncodeMs] = useState<number | null>(null);
  const [parsecTelemetry, setParsecTelemetry] = useState<ParsecTelemetryPayload | null>(null);
  const [recoverStalls, setRecoverStalls] = useState(true);
  const recoverStallsRef = useRef(recoverStalls);
  recoverStallsRef.current = recoverStalls;
  const [activeCodecLabel, setActiveCodecLabel] = useState<string>("H.265");
  const [gamepadPort, setGamepadPort] = useState<number | null>(null);
  const [gamepadError, setGamepadError] = useState<string | null>(null);
  const [bitrateLimit, setBitrateLimit] = useState(MAX_STREAM_BITRATE_MBPS);
  /** The host's screens. Null until the host says it can switch, as older hosts never do. */
  const [hostScreens, setHostScreens] = useState<HostScreens | null>(null);
  /** The host has been asked and has not answered yet. */
  const [screenAsked, setScreenAsked] = useState(false);
  const [screenFeedback, setScreenFeedback] = useState<string | null>(null);
  const hostScreensRef = useRef(hostScreens);
  hostScreensRef.current = hostScreens;
  const [bitrateFeedback, setBitrateFeedback] = useState<string | null>(null);
  /** Highest bitrate this session reached while the stream was steady. */
  const [steadyMbps, setSteadyMbps] = useState(0);

  useEffect(() => {
    if (!hasTauriRuntime()) return;
    const sub = listen<number>("vmax://host-encode-ms", ({ payload }) => setHostEncodeMs(payload));
    const pad = listen<number | null>("vmax://gamepad-port", ({ payload }) => setGamepadPort(payload));
    const parsec = listen<ParsecTelemetryPayload>("vmax://parsec-telemetry", ({ payload }) => {
      setParsecTelemetry(payload);
      if (payload.encodeMs > 0) {
        setHostEncodeMs(payload.encodeMs);
      }
    });
    return () => {
      void sub.then((release) => release()).catch(() => {});
      void pad.then((release) => release()).catch(() => {});
      void parsec.then((release) => release()).catch(() => {});
    };
  }, []);

  const [panelTab, setPanelTab] = useState<PanelTab>(touchFirst ? "controls" : "performance");
  const [gaming, setGaming] = useState(false);
  const [editingController, setEditingController] = useState(false);
  const [controllerLayout, setControllerLayout] = useState(loadControllerLayout);
  // The layout can also be changed in Settings.
  useEffect(() => { if (!settingsOpen && !gameRef.current) setControllerLayout(loadControllerLayout()); }, [settingsOpen]);

  // Settings that belong to one game, and what was used before it.
  const [profiles, setProfiles] = useState<GameProfiles>(loadProfiles);
  const [game, setGame] = useState<string | null>(null);
  const gameRef = useRef(game);
  gameRef.current = game;
  const beforeGame = useRef({ mbps: MAX_STREAM_BITRATE_MBPS, fps: 0 });
  const [fpsLimit, setFpsLimit] = useState(0);
  const fpsLimitRef = useRef(fpsLimit);
  fpsLimitRef.current = fpsLimit;
  const reportScreen = useRef<(() => void) | null>(null);
  useEffect(() => reportScreen.current?.(), [fpsLimit]);

  const [drawing, setDrawing] = useState(false);
  const [recording, setRecording] = useState(false);
  const [savingPicture, setSavingPicture] = useState(false);
  /** Decodes one whole picture with this device's own decoder settings. */
  const decodeStill = useRef<((bytes: Uint8Array) => Promise<Blob>) | null>(null);
  useEffect(() => {
    if (!hasTauriRuntime()) return;
    const finished = listen<{ saved: string | null; files: number; error: string | null }>("vmax://recording", ({ payload: { saved, files, error } }) => {
      setRecording(false);
      if (error) onNotice(`Recording stopped: ${error}`);
      if (saved) onNotice(`Saved to ${saved}${files > 1 ? ` and ${files - 1} more, because the stream changed size` : ""}`);
      else if (!error) onNotice("Nothing was recorded.");
    });
    return () => void finished.then((stop) => stop()).catch(() => {});
  }, [onNotice]);
  const touchControllerAvailable = touchAvailable && hasTauriRuntime();
  // On a touch-screen PC a tap should land where the finger is, like a pen or mouse.
  const [mouseMode, setMouseMode] = useState<"trackpad" | "direct">(() => (touchFirst ? "trackpad" : "direct"));
  useEffect(() => setMouseMode(touchFirst ? "trackpad" : "direct"), [touchFirst]);
  const [keyboardOpen, setKeyboardOpen] = useState(false);
  const [shortcutKeysOpen, setShortcutKeysOpen] = useState(false);
  const [heldModifiers, setHeldModifiers] = useState<readonly string[]>([]);
  const heldModifiersRef = useRef<readonly string[]>([]);
  const [pointerLocked, setPointerLocked] = useState(false);
  const [pointerLockError, setPointerLockError] = useState("");
  const windowsClient = /Windows/.test(navigator.userAgent) && hasTauriRuntime();
  const androidClient = /Android/i.test(navigator.userAgent) && hasTauriRuntime();
  const linuxClient = LINUX_DESKTOP && hasTauriRuntime();
  // Windows takes keys with a keyboard hook; Linux gives this window the whole keyboard.
  const shortcutCaptureClient = windowsClient || linuxClient;
  const [releaseKey, setReleaseKey] = useState(savedReleaseKey);
  const releaseKeyRef = useRef(releaseKey);
  releaseKeyRef.current = releaseKey;
  const lastCapturedEscape = useRef(0);
  const [keyboardCapture, setKeyboardCapture] = useState(false);
  const [captureError, setCaptureError] = useState("");
  const keyboardCaptured = useRef(false);
  const captureRequest = useRef(0);
  const pressedMouse = useRef(new Set<number>());
  // Phones have no pointer lock: this sends the trackpad as movement instead.
  const [relativeMouse, setRelativeMouse] = useState(false);
  const relativeMouseRef = useRef(relativeMouse);
  relativeMouseRef.current = relativeMouse;
  // A game on the host hid its cursor, so the next click should lock ours.
  const remoteCursorHidden = useRef(false);
  const autoLocked = useRef(false);
  // The player is still holding their keys when the game, not the player, ends the lock.
  const keepHeldOnUnlock = useRef(false);
  const releaseMouse = useCallback(() => {
    for (const button of pressedMouse.current) {
      void dispatchRemoteInput({ kind: "mouse_button", button, pressed: false });
    }
    pressedMouse.current.clear();
  }, []);

  const sendKey = useCallback((code: string, pressed: boolean) => {
    const scanCode = keyboardCodeToAtScancode(code);
    if (scanCode !== null) void dispatchRemoteInput({ kind: "key", scanCode, pressed, modifiers: 0 });
  }, []);
  const holdModifiers = useCallback((codes: readonly string[]) => {
    const held = heldModifiersRef.current;
    for (const code of held) if (!codes.includes(code)) sendKey(code, false);
    for (const code of codes) if (!held.includes(code)) sendKey(code, true);
    heldModifiersRef.current = codes;
    setHeldModifiers(codes);
  }, [sendKey]);
  useEffect(() => {
    // Attaching a keyboard hides the shortcut keys; a held one must not stay down.
    if (!touchFirst) {
      holdModifiers([]);
      setShortcutKeysOpen(false);
    }
  }, [touchFirst, holdModifiers]);
  /** Presses the keys in order and lets them go in reverse; modifiers already held stay down. */
  const pressKeys = useCallback((codes: readonly string[]) => {
    const keys = codes.filter((code) => !heldModifiersRef.current.includes(code));
    for (const code of keys) sendKey(code, true);
    window.setTimeout(() => {
      for (const code of [...keys].reverse()) sendKey(code, false);
    }, KEY_PRESS_MS);
  }, [sendKey]);

  // The user asked for the shortcuts back, so only a click on the stream sends them away again.
  const keptByUser = useRef(false);
  const captureHinted = useRef(false);
  const [socialOpen, setSocialOpen] = useState(false);
  const releaseKeyboardCapture = useCallback(() => {
    const captureId = captureRequest.current;
    captureRequest.current = 0;
    if (!keyboardCaptured.current) return;
    keyboardCaptured.current = false;
    setKeyboardCapture(false);
    void invoke("set_fullscreen_keyboard_capture", {
      enabled: false,
      shortcutScan: 0,
      shortcutModifiers: 0,
      captureId,
    }).catch(() => {});
  }, []);

  const [hasFirstFrame, setHasFirstFrame] = useState(false);
  /** Connected for a while and still no picture: offer a way on instead of an endless wait. */
  const [noPicture, setNoPicture] = useState(false);
  useEffect(() => {
    setNoPicture(false);
    if (!connected || hasFirstFrame) return;
    const timer = window.setTimeout(() => setNoPicture(true), 8_000);
    return () => window.clearTimeout(timer);
  }, [connected, hasFirstFrame]);
  const [nativeVideo, setNativeVideo] = useState(false);
  /** Why the graphics card isn't playing the stream directly. */
  const [nativeProblem, setNativeProblem] = useState<string | null>(null);
  /** Quarter turns clockwise. On Android the phone's own picture turns instead. */
  const [turn, setTurn] = useState(0);
  const turnRef = useRef(turn);
  turnRef.current = turn;
  const [upright, setUpright] = useState(false);
  /** One host screen on each monitor, once the host shows all of them. */
  const [perMonitor, setPerMonitor] = useState(false);
  const spanning = perMonitor && !mini && connected && nativeVideo && isAllScreens(hostScreens);
  const spanCount = spanning ? hostScreens?.displays.length ?? 0 : 0;
  useEffect(() => {
    onSpan?.(spanCount);
    return () => onSpan?.(0);
  }, [spanCount, onSpan]);
  useEffect(() => { if (!connected) { setPerMonitor(false); setTurn(0); } }, [connected]);
  const nativeVideoRef = useRef(false);
  const connectedRef = useRef(connected);
  connectedRef.current = connected;
  const nativeFrameSeen = useRef(false);

  useEffect(() => {
    if (!nativeVideo || !connected) nativeFrameSeen.current = false;
    else if (nativeFps > 0) nativeFrameSeen.current = true;
  }, [connected, nativeFps, nativeVideo]);
  const webviewDecoderReset = useRef<(() => void) | null>(null);
  const [streamNotice, setStreamNotice] = useState<string>("Waiting for the first picture…");
  const [streamSize, setStreamSize] = useState<{ w: number; h: number } | null>(null);
  const [playback, setPlayback] = useState<{
    fps: number;
    decodeFps: number;
    discardedFps: number;
    decodeMs: number | null;
    videoMbps: number;
    intervalMs: number;
    jitterMs: number;
    superseded: number;
    renderMs: number | null;
  } | null>(null);

  /** Something of Desklasso covers the stream. */
  const covered = !mini && (settingsOpen || editingController);
  const away = covered || held;
  const settingsOpenRef = useRef(away);
  settingsOpenRef.current = away;
  // The host decides and enforces this; here it only keeps the mouse and keyboard free.
  const { control } = social;
  const watching = onlyWatches(control);
  const noControl = control !== null && !control.keyboard && !control.mouse;
  const inputBlocked = away || noControl;
  const { askControl, controlAsked } = social;
  const controlBefore = useRef(control);
  useEffect(() => {
    const before = controlBefore.current;
    controlBefore.current = control;
    if (!before || !control || onlyWatches(before) === watching) return;
    onNotice(watching ? "The host took control back. You can still watch." : "The host gave you control.");
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [control]);
  const desktopTouchEnabled =
    connected && hasFirstFrame && touchAvailable && !inputBlocked && !gaming;
  const desktopTouchRef = useRef(desktopTouchEnabled);
  desktopTouchRef.current = desktopTouchEnabled;
  const pendingTap = useRef<number | null>(null);
  const composing = useRef(false);
  const textQueue = useRef(Promise.resolve());
  const touchQueue = useRef(Promise.resolve());
  const pendingMotion = useRef<{ input: RemoteInputPayload } | null>(null);

  const dims = RESOLUTION_DIMENSIONS[resolution];

  useEffect(() => {
    if (!shortcutCaptureClient) return;
    const subscription = listen<{ id: number; byUser: boolean }>("vmax://keyboard-capture-released", ({ payload }) => {
      if (payload.id !== captureRequest.current) return;
      keptByUser.current ||= payload.byUser;
      captureRequest.current = 0;
      keyboardCaptured.current = false;
      setKeyboardCapture(false);
      if (document.pointerLockElement === canvasRef.current) document.exitPointerLock?.();
    });
    return () => {
      releaseKeyboardCapture();
      void subscription.then((unlisten) => unlisten()).catch(() => {});
    };
  }, [shortcutCaptureClient, releaseKeyboardCapture]);

  useEffect(() => {
    if (!hasTauriRuntime()) return;
    let disposed = false;
    const applyNativeState = (state: {
      active: boolean;
      width?: number | null;
      height?: number | null;
    }) => {
      if (disposed) return;
      const wasNative = nativeVideoRef.current;
      nativeVideoRef.current = state.active;
      setNativeVideo(state.active);
      if (!state.active) {
        if (wasNative) webviewDecoderReset.current?.();
        return;
      }
      setHasFirstFrame(true);
      if (state.width && state.height) {
        setStreamSize({ w: state.width, h: state.height });
        const canvas = canvasRef.current;
        if (canvas) {
          if (canvas.width !== state.width) canvas.width = state.width;
          if (canvas.height !== state.height) canvas.height = state.height;
        }
      }
    };
    let routeEventSeen = false;
    const stop = listen<{
      active: boolean;
      width?: number | null;
      height?: number | null;
    }>("vmax://native-video", ({ payload }) => {
      routeEventSeen = true;
      applyNativeState(payload);
    });
    void invoke<{
      active: boolean;
      width?: number | null;
      height?: number | null;
    }>("native_video_state")
      .then((state) => {
        if (!routeEventSeen) applyNativeState(state);
      })
      .catch(() => {});
    return () => {
      disposed = true;
      void stop.then((unlisten) => unlisten()).catch(() => {});
    };
  }, []);

  useEffect(() => {
    if (!windowsClient || !connected || nativeVideo) {
      setNativeProblem(null);
      return;
    }
    const read = () => void invoke<string | null>("native_video_problem").then(setNativeProblem).catch(() => {});
    read();
    const timer = window.setInterval(read, 2000);
    return () => window.clearInterval(timer);
  }, [windowsClient, connected, nativeVideo]);

  // Linux draws native video under the WebView, so the page must let it show through.
  useEffect(() => {
    if (!linuxClient) return;
    const root = document.documentElement;
    root.classList.toggle("vmax-native-video", nativeVideo);
    return () => root.classList.remove("vmax-native-video");
  }, [linuxClient, nativeVideo]);

  useEffect(() => {
    if (!windowsClient && !androidClient && !linuxClient) return;
    let lastLayout = "";
    let disposed = false;
    let inFlight = false;
    const update = () => {
      const canvas = canvasRef.current;
      if (!canvas || disposed || inFlight) return;
      const scale = window.devicePixelRatio || 1;
      const spread = spanning ? onePerMonitor(hostScreens, monitors) : null;
      if (spread) piecesOf.set(canvas, spread.map((piece) => ({ ...piece, to: piece.to.map((edge) => edge / scale) as Edges })));
      else piecesOf.delete(canvas);
      const bounds = getVideoBounds(canvas);
      if (!bounds) return;
      const pixels = (x: number, y: number, width: number, height: number) => ({
        x: Math.round(x * scale),
        y: Math.round(y * scale),
        width: Math.round((x + width) * scale) - Math.round(x * scale),
        height: Math.round((y + height) * scale) - Math.round(y * scale),
      });
      // Each hole is the control's own shape, rounded corners included: the WebView
      // shows black wherever a hole is bigger than its control. Whole CSS pixels keep
      // sub-pixel layout changes from repainting the video.
      const hole = (element: Element) => {
        const rect = element.getBoundingClientRect();
        const left = Math.floor(rect.left);
        const top = Math.floor(rect.top);
        const width = Math.ceil(rect.right) - left;
        const height = Math.ceil(rect.bottom) - top;
        const { rx, ry } = cornerRadius(getComputedStyle(element).borderTopLeftRadius, width, height);
        return { ...pixels(left, top, width, height), rx: Math.round(rx * scale), ry: Math.round(ry * scale) };
      };
      const controls = windowsClient
        ? Array.from(document.querySelectorAll("[data-stream-controls]:not([data-native-video-group]), [data-native-video-group] > *, [data-native-video-overlay]"))
            .filter((element) => {
              const rect = element.getBoundingClientRect();
              return rect.width > 0 && rect.height > 0;
            })
            .map(hole)
        : [];
      const picture = pixels(bounds.rect.x + bounds.x, bounds.rect.y + bounds.y, bounds.width, bounds.height);
      const layout = {
        picture,
        pieces: spread?.map((piece) => ({ ...piece, to: piece.to.map(Math.round) }))
          ?? (turn ? [{ from: [0, 0, 1, 1], to: [0, 0, picture.width, picture.height], turn }] : []),
        controls,
        sharpness: Math.round(Math.max(0, Math.min(100, viewerSharpness))),
        // Android may call the page hidden while the stream plays on in a small window.
        visible: connected && (!document.hidden || document.documentElement.classList.contains("vmax-small-window")) && (!windowsClient || !covered),
      };
      const key = JSON.stringify([layout, nativeVideoRef.current]);
      if (key === lastLayout) return;
      inFlight = true;
      lastLayout = key;
      void invoke("layout_native_video", { layout }).catch((error) => {
        console.warn("Native video layout failed", error);
      }).finally(() => { inFlight = false; });
    };
    const observer = new ResizeObserver(update);
    if (canvasRef.current) observer.observe(canvasRef.current);
    const timer = window.setInterval(update, 100);
    document.addEventListener("visibilitychange", update);
    update();
    return () => {
      disposed = true;
      observer.disconnect();
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", update);
    };
    // Re-run on overlay changes so the hole opens with the overlay, not up to 100 ms later.
  }, [windowsClient, androidClient, linuxClient, connected, covered, viewerSharpness, overlayVisible, panelTab, pictureFit, socialOpen, turn, spanning, hostScreens, monitors]);

  useEffect(() => {
    if (!connected || inputBlocked) releaseKeyboardCapture();
    if (!connected || inputBlocked) releaseMouse();
  }, [fullscreen, connected, inputBlocked, releaseKeyboardCapture, releaseMouse]);

  useEffect(() => {
    if (connected && !inputBlocked && !touchFirst)
      canvasRef.current?.focus({ preventScroll: true });
  }, [connected, inputBlocked, touchFirst]);

  function saveControllerLayout(layout: ControllerLayout) {
    if (game) keepForGame({ layout });
    else if (!storeControllerLayout(layout)) return false;
    setControllerLayout(layout);
    setEditingController(false);
    return true;
  }

  const toggleKeyboardCapture = async () => {
    keptByUser.current = keyboardCaptured.current;
    if (keyboardCaptured.current) {
      releaseKeyboardCapture();
      return;
    }
    setOverlayVisible(false);
    await captureShortcuts();
  };

  // Win, Alt+Tab and other system shortcuts go to the host while the stream window is in front.
  const captureShortcuts = async () => {
    if (!shortcutCaptureClient || !connected || inputBlocked || keyboardCaptured.current) return;
    const shortcutScan = keyboardCodeToAtScancode(releaseKey);
    if (shortcutScan === null) return;
    const request = ++nextKeyboardCaptureId;
    captureRequest.current = request;
    keyboardCaptured.current = true;
    try {
      await invoke("set_fullscreen_keyboard_capture", {
        enabled: true,
        shortcutScan,
        shortcutModifiers: 6,
        captureId: request,
      });
      if (request !== captureRequest.current) {
        if (!keyboardCaptured.current) {
          await invoke("set_fullscreen_keyboard_capture", {
            enabled: false,
            shortcutScan: 0,
            shortcutModifiers: 0,
            captureId: request,
          });
        }
        return;
      }
      setCaptureError("");
      setKeyboardCapture(true);
      if (!captureHinted.current) {
        captureHinted.current = true;
        onNotice("Alt+Tab and Win go to the host. Press Esc twice to keep them here.");
      }
    } catch (error) {
      if (request !== captureRequest.current) return;
      keyboardCaptured.current = false;
      if (!String(error).includes("not in front")) setCaptureError(String(error));
    }
  };

  const captureLatest = useRef(captureShortcuts);
  captureLatest.current = captureShortcuts;
  const overlayVisibleRef = useRef(overlayVisible);
  overlayVisibleRef.current = overlayVisible;
  // Shortcuts belong to the host from the first picture on, and again whenever the window comes
  // back to the front, until the user takes them back. Typing in a panel keeps them here.
  // The timer turns them on again after a reconnect, or when the window is in front but the page
  // never heard that it got the focus. On Windows the app itself checks that it is in front.
  useEffect(() => {
    if (!shortcutCaptureClient || !connected || !hasFirstFrame || inputBlocked || touchFirst) return;
    const capture = () => {
      if (!keptByUser.current && !overlayVisibleRef.current && (windowsClient || document.hasFocus()) && !document.activeElement?.closest(".stream-social, [data-stream-controls] :is(input, textarea, select)"))
        void captureLatest.current();
    };
    const typing = (event: FocusEvent) => {
      if (event.target instanceof Element && event.target.matches("input, textarea, select") && event.target.closest("[data-stream-controls]"))
        releaseKeyboardCapture();
    };
    const focused = () => {
      keptByUser.current = false;
      capture();
    };
    capture();
    const timer = window.setInterval(capture, 500);
    window.addEventListener("focus", focused);
    document.addEventListener("focusin", typing);
    return () => {
      window.clearInterval(timer);
      window.removeEventListener("focus", focused);
      document.removeEventListener("focusin", typing);
    };
  }, [shortcutCaptureClient, connected, hasFirstFrame, inputBlocked, touchFirst, socialOpen, releaseKeyboardCapture]);

  const changeKeyboard = useCallback((visible: boolean) => {
    const field = keyboardRef.current;
    if (!field) return;
    if (visible) {
      if (document.activeElement !== field) {
        field.value = KEYBOARD_SENTINEL;
        field.focus({ preventScroll: true });
        field.setSelectionRange(1, 1);
      }
    } else {
      composing.current = false;
      field.blur();
    }
    setKeyboardOpen(visible);
    if (hasTauriRuntime()) void invoke("set_remote_keyboard", { visible }).catch(() => {});
  }, []);

  const cancelFocus = useCallback(() => {
    pendingTap.current = null;
  }, []);
  const nextTap = useCallback(() => {
    pendingTap.current = ++remoteTapId;
    return remoteTapId;
  }, []);
  const showTouchCursor = useCallback((point: StreamPoint) => {
    const cursor = touchCursorRef.current;
    const canvas = canvasRef.current;
    const bounds = canvas && getVideoBounds(canvas);
    if (!cursor || !bounds) return;
    lastTouchPoint.current = point;
    const shown = unturn(point, 4 - turnOf(canvas));
    cursor.style.transform = `translate(${bounds.x + bounds.width * shown.xNorm}px, ${bounds.y + bounds.height * shown.yNorm}px)`;
    cursor.hidden = false;
  }, []);
  const sendDesktopTouch = useCallback(
    (input: RemoteInputPayload) => {
      if (input.kind === "touch_pointer" || input.kind === "mouse_move_abs")
        showTouchCursor(input);
      else if (input.kind === "mouse_move_rel" && touchCursorRef.current) touchCursorRef.current.hidden = true;
      const motion =
        input.kind === "mouse_move_abs" ||
        input.kind === "mouse_move_rel" ||
        (input.kind === "touch_pointer" && input.action === "drag");
      if (motion && pendingMotion.current?.input.kind === input.kind) {
        const queued = pendingMotion.current.input;
        pendingMotion.current.input = input.kind === "mouse_move_rel" && queued.kind === "mouse_move_rel"
          ? { ...input, dx: queued.dx + input.dx, dy: queued.dy + input.dy }
          : input;
        return;
      }
      const next = { input };
      pendingMotion.current = motion ? next : null;
      touchQueue.current = touchQueue.current.then(async () => {
        if (pendingMotion.current === next) pendingMotion.current = null;
        await dispatchRemoteInput(next.input);
      });
    },
    [showTouchCursor],
  );
  const isRelativeMouse = useCallback(() => relativeMouseRef.current || remoteCursorHidden.current, []);
  const desktopTouch = useDesktopTouch(
    desktopTouchEnabled,
    mouseMode,
    mapCanvasPointerNormalized,
    sendDesktopTouch,
    nextTap,
    cancelFocus,
    isRelativeMouse,
  );
  const mouseButtonsVisible = desktopTouchEnabled && mouseMode === "trackpad";
  useEffect(() => {
    if (!mouseButtonsVisible) releaseMouse();
  }, [mouseButtonsVisible, releaseMouse]);

  useEffect(() => {
    if (!desktopTouchEnabled) {
      cancelFocus();
      if (document.activeElement === keyboardRef.current) changeKeyboard(false);
    }
    if (!connected) setGaming(false);
    if (!desktopTouchEnabled) holdModifiers([]);
  }, [desktopTouchEnabled, connected, cancelFocus, changeKeyboard, holdModifiers]);

  useEffect(() => {
    if (!desktopTouchEnabled || !hardwareCursor || !canvasRef.current) {
      lastTouchPoint.current = null;
      return;
    }
    const observer = new ResizeObserver(() => {
      if (lastTouchPoint.current) showTouchCursor(lastTouchPoint.current);
    });
    observer.observe(canvasRef.current);
    return () => observer.disconnect();
  }, [desktopTouchEnabled, hardwareCursor, showTouchCursor]);

  useEffect(() => {
    // A PC types on its own keyboard, so tapping a text box must not open the phone keyboard.
    if (!touchFirst || !hasTauriRuntime()) return;
    let disposed = false;
    const stop = listen<{ tapId: number; editable: boolean }>(
      "vmax://text-focus",
      ({ payload }) => {
        if (disposed || !desktopTouchRef.current || pendingTap.current !== payload.tapId) return;
        cancelFocus();
        if (payload.editable || document.activeElement === keyboardRef.current) {
          changeKeyboard(payload.editable);
        }
      },
    );
    return () => {
      disposed = true;
      void stop.then((unlisten) => unlisten()).catch(() => {});
      if (hasTauriRuntime() && document.activeElement === keyboardRef.current) {
        void invoke("set_remote_keyboard", { visible: false }).catch(() => {});
      }
    };
  }, [touchFirst, cancelFocus, changeKeyboard]);

  const forwardText = (text: string) => {
    if (text && desktopTouchRef.current && hasTauriRuntime()) {
      // Typed text arrives as characters, which shortcuts ignore: send real keys while Ctrl, Alt or Win is held.
      const code = heldModifiersRef.current.length && text.length === 1 ? characterToCode(text) : null;
      if (code) {
        pressKeys([code]);
        return;
      }
      textQueue.current = textQueue.current.then(() =>
        invoke<void>("send_remote_text", { text }).catch(() => {}),
      );
    }
  };
  const flushText = (field: HTMLTextAreaElement) => {
    forwardText(field.value.replace(KEYBOARD_SENTINEL, ""));
    field.value = KEYBOARD_SENTINEL;
    field.setSelectionRange(1, 1);
  };
  const handleKeyboardInput = (event: FormEvent<HTMLTextAreaElement>) => {
    const input = event.nativeEvent as InputEvent;
    if (composing.current || input.isComposing) return;
    if (input.inputType === "deleteContentBackward") forwardText("\b");
    flushText(event.currentTarget);
  };

  useEffect(() => {
    if (!hasTauriRuntime()) return;
    const stop = listen<boolean>("vmax://remote-cursor", ({ payload: visible }) => {
      remoteCursorHidden.current = !visible;
      if (visible && autoLocked.current) {
        autoLocked.current = false;
        keepHeldOnUnlock.current = document.pointerLockElement === canvasRef.current;
        document.exitPointerLock?.();
      }
    });
    return () => {
      remoteCursorHidden.current = false;
      void stop.then((unlisten) => unlisten()).catch(() => {});
    };
  }, []);

  // On Android a USB or Bluetooth mouse is captured natively (tools/VmaxPointer.kt), which
  // sends its raw counts straight to the host; the page only learns whether it holds.
  const setAndroidCapture = useCallback((active: boolean) => {
    void invoke("set_mouse_capture", { active }).catch((error) => {
      console.warn("Mouse capture failed", error);
    });
  }, []);
  useEffect(() => {
    if (!androidClient) return;
    const onCapture = (event: Event) => {
      const captured = (event as CustomEvent<boolean>).detail === true;
      if (!captured) autoLocked.current = false;
      setPointerLocked(captured);
      setMouseLockKind(captured ? "raw" : null);
    };
    window.addEventListener("vmax-mouse-capture", onCapture);
    return () => {
      window.removeEventListener("vmax-mouse-capture", onCapture);
      setAndroidCapture(false);
    };
  }, [androidClient, setAndroidCapture]);
  useEffect(() => {
    if (androidClient && pointerLocked && (!connected || inputBlocked || overlayVisible)) setAndroidCapture(false);
  }, [androidClient, pointerLocked, connected, inputBlocked, overlayVisible, setAndroidCapture]);

  useEffect(() => {
    function handlePointerLockChange() {
      const locked = document.pointerLockElement === canvasRef.current;
      if (!locked) autoLocked.current = false;
      setPointerLocked(locked);
    }
    document.addEventListener("pointerlockchange", handlePointerLockChange);
    return () => {
      document.removeEventListener("pointerlockchange", handlePointerLockChange);
      if (document.pointerLockElement === canvasRef.current) {
        document.exitPointerLock?.();
      }
    };
  }, []);

  // The open menu needs the mouse and the keyboard on this device.
  const recapture = useRef(false);
  useEffect(() => {
    if (overlayVisible) {
      recapture.current = keyboardCaptured.current;
      releaseKeyboardCapture();
      if (document.pointerLockElement === canvasRef.current) document.exitPointerLock?.();
    } else if (recapture.current) {
      // Closing the menu gives the keyboard back to the host without a click on the picture.
      recapture.current = false;
      if (!connected || inputBlocked) return;
      canvasRef.current?.focus({ preventScroll: true });
      void captureShortcuts();
    }
  }, [overlayVisible]);

  // Android's Back would leave the app in the middle of a stream.
  useEffect(() => {
    if (!androidClient || !connected) return;
    const listener = onBackButtonPress(() => {
      if (settingsOpenRef.current) return;
      setOverlayVisible((visible) => !visible);
    });
    return () => void listener.then((back) => back.unregister()).catch(() => {});
  }, [androidClient, connected]);

  useEffect(() => {
    if (!hasTauriRuntime()) return;
    const stop = listen<unknown>("vmax://host-displays", ({ payload }) => {
      const menu = parseHostScreens(payload);
      setHostScreens(menu);
      setScreenFeedback(null);
      if (!menu?.can_ask) setScreenAsked(false);
    });
    return () => {
      void stop.then((off) => off()).catch(() => {});
    };
  }, []);

  const chooseScreen = useCallback(async (id: string | null, onePerMonitor = false) => {
    setPerMonitor(onePerMonitor);
    const menu = hostScreensRef.current;
    if (!menu?.can_switch && !menu?.can_ask) return;
    setScreenFeedback(null);
    try {
      await invoke("switch_host_display", { id });
      if (!menu.can_switch) setScreenAsked(true);
    } catch (error) {
      setScreenFeedback(String(error));
    }
  }, []);

  useEffect(() => {
    function nextHostScreen() {
      const menu = hostScreensRef.current;
      if (menu) void chooseScreen(nextScreen(menu));
    }
    function handleScreenHotkey(event: KeyboardEvent) {
      if (!event.ctrlKey || !event.shiftKey || event.altKey || event.code !== "KeyD") return;
      if (!hostScreensRef.current?.can_switch && !hostScreensRef.current?.can_ask) return;
      event.preventDefault();
      event.stopPropagation();
      if (!event.repeat) nextHostScreen();
    }
    window.addEventListener("keydown", handleScreenHotkey, true);
    // While keys go to the host, the keyboard hook reports the hotkey instead.
    const hooked = hasTauriRuntime() ? listen("vmax://next-host-screen", nextHostScreen) : null;
    return () => {
      window.removeEventListener("keydown", handleScreenHotkey, true);
      void hooked?.then((off) => off()).catch(() => {});
    };
  }, [chooseScreen]);

  useEffect(() => {
    function handleOverlayHotkey(event: KeyboardEvent) {
      if (!event.ctrlKey || !event.shiftKey || event.altKey) return;
      if (event.key.toLowerCase() !== "m") return;
      event.preventDefault();
      event.stopPropagation();
      setOverlayVisible((visible) => !visible);
    }
    window.addEventListener("keydown", handleOverlayHotkey, true);
    // While keys go to the host, the keyboard hook reports the hotkey instead.
    const hooked = hasTauriRuntime()
      ? listen("vmax://toggle-stream-overlay", () => setOverlayVisible((visible) => !visible))
      : null;
    return () => {
      window.removeEventListener("keydown", handleOverlayHotkey, true);
      void hooked?.then((off) => off()).catch(() => {});
    };
  }, []);

  useEffect(() => {
    if (!hasTauriRuntime()) {
      return;
    }

    let cancelled = false;
    let decoder: VideoDecoder | null = null;
    let activeDecoderConfig: VideoDecoderConfig | null = null;
    let activeCodecByte = 0;
    let awaitingKeyframe = true;
    let lastSubmittedFrame: number | null = null;
    // Decode-everything, drop-at-present: backlog alone never tears down the
    // reference chain (see lib/decodeHealth.ts).
    const decoderHealth = new DecoderHealth();
    let receivedFirstFrame = false;
    let lastKeyframeReqMs = -Infinity;
    let av1Config: VideoDecoderConfig | null = null;
    let hevcConfig: VideoDecoderConfig | null = null;
    let hevcMain10Config: VideoDecoderConfig | null = null;
    let hevc444Config: VideoDecoderConfig | null = null;
    let fullChromaCodec: string | null = null;
    let hevcSize: VideoSize | null = null;
    const decodeFailures = new Map<number, number>();
    const rejectedCodecs = new Set<number>();
    const isAndroid = /Android/i.test(navigator.userAgent);
    let refreshHz = 0;

    const screenHz = () => invoke<number>("viewer_refresh_hz").catch(() => 0);
    // The window may move to another screen, or the screen may change its rate.
    const screenTimer = window.setInterval(() => {
      if (!subscribed || document.hidden) return;
      void screenHz().then((hz) => {
        if (cancelled || !hz || hz === refreshHz) return;
        refreshHz = hz;
        void reportCapabilities(isAndroid).catch(() => {});
      });
    }, 3000);

    async function reportCapabilities(includeNative: boolean) {
      const preferred: Array<"av1" | "hevc" | "h264"> = [];
      if (av1Config && !rejectedCodecs.has(CODEC_AV1)) preferred.push("av1");
      if (hevcConfig && !rejectedCodecs.has(CODEC_HEVC)) preferred.push("hevc");
      preferred.push("h264");
      const scale = window.devicePixelRatio || 1;
      await invoke("report_client_capabilities", {
        fpsLimit: fpsLimitRef.current || null,
        codecs: preferred,
        nativeDecoder: includeNative,
        display: {
          deviceType: isAndroid ? "mobile" : "desktop",
          screenWidth: Math.min(16384, Math.round(window.screen.width * scale)),
          screenHeight: Math.min(16384, Math.round(window.screen.height * scale)),
          // Hosts up to 7.8.3 ignore a screen that says more than 240.
          maxRefreshHz: Math.min(240, refreshHz),
          maxDecodeMbps: 0,
          supportsHaptics: isAndroid || /Windows|Linux/i.test(navigator.userAgent),
          hevc444: Boolean(hevc444Config && !rejectedCodecs.has(CODEC_HEVC_444)),
          hevcMain10: Boolean(hevcMain10Config && hevcConfig && !rejectedCodecs.has(CODEC_HEVC_MAIN10)),
        },
      });
    }
    reportScreen.current = () => { if (subscribed) void reportCapabilities(isAndroid).catch(() => {}); };
    let h264Config: DecoderConfigWithLatency = {
      codec: H264_CANDIDATE_STRINGS[0],
      optimizeForLatency: true,
      latencyMode: "realtime",
    };
    const decodeSubmittedAt = new Map<number, number>();
    let emaDecodeMs: number | null = null;
    let videoBytes = 0;
    let drawnFrames = 0;
    let decodedFrames = 0;
    let discardedFrames = 0;
    let lastPacketCount = watchdogNetwork.current.received;
    let lastStallResetAt = -Infinity;
    let decodeSamples = 0;
    let decodeTotalMs = 0;
    let lastPlaybackSample = performance.now();
    let subscribed = false;
    let frameChannelId: number | undefined;
    let lastCodecLabel = "";

    // Vsync-paced presentation: at most one draw per display refresh and the
    // newest decoded frame always wins. Presenting straight from the decoder
    // callback handed the compositor two frames for one refresh and let a
    // backlog of already-decoded frames turn into permanent display latency.
    const presenter = new FramePresenter(
      () => canvasRef.current,
      () => fallbackCanvasRef.current,
      () => sharpnessRef.current,
      {
        onSize: (width, height) => setStreamSize({ w: width, h: height }),
        onDrawn: () => {
          drawnFrames++;
          if (!receivedFirstFrame) {
            receivedFirstFrame = true;
            setHasFirstFrame(true);
          }
        },
      },
    );

    const playbackTimer = window.setInterval(() => {
      const now = performance.now();
      const elapsedMs = Math.max(1, now - lastPlaybackSample);
      const presentWindow = presenter.takeWindow();
      if (subscribed && connectedRef.current && !nativeVideoRef.current) {
        const windowDecodeMs = decodeSamples ? decodeTotalMs / decodeSamples : emaDecodeMs;
        if (windowDecodeMs !== null && windowDecodeMs > 0) {
          void invoke("report_client_decode_latency", {
            decodeUs: Math.round(windowDecodeMs * 1000),
          }).catch(() => {});
        }
        const measuredMbps = (videoBytes * 8) / elapsedMs / 1000;
        setPlayback({
          fps: Math.round((drawnFrames * 1000) / elapsedMs),
          decodeFps: Math.round((decodedFrames * 1000) / elapsedMs),
          discardedFps: Math.round(((discardedFrames + presentWindow.superseded) * 1000) / elapsedMs),
          decodeMs: windowDecodeMs,
          videoMbps: measuredMbps,
          intervalMs: presentWindow.intervalMs,
          jitterMs: presentWindow.jitterMs,
          superseded: presentWindow.superseded,
          renderMs: presentWindow.renderMs,
        });
      }
      const net = watchdogNetwork.current;
      const received = Math.max(0, net.received - lastPacketCount);
      lastPacketCount = net.received;
      if (subscribed && connectedRef.current && !nativeVideoRef.current) {
        console.info("CLIENT", {
          recv_pkts: received,
          dec_fps: Math.round(decodedFrames * 1000 / elapsedMs),
          render_fps: Math.round(drawnFrames * 1000 / elapsedMs),
          rtt: net.pingMs,
          path: net.path,
        });
      }
      const waitingForFirstFrame = nativeVideoRef.current
        ? !nativeFrameSeen.current
        : !receivedFirstFrame || awaitingKeyframe;
      if (subscribed && connectedRef.current && !document.hidden && waitingForFirstFrame) {
        requestSyncKeyframe("awaiting_first_frame");
      }
      if (
        connectedRef.current &&
        !nativeVideoRef.current &&
        !document.hidden &&
        received > 0 &&
        (decodedFrames === 0 || drawnFrames === 0) &&
        now - lastStallResetAt >= 1_000 &&
        recoverStallsRef.current
      ) {
        lastStallResetAt = now;
        resetDecoder();
        requestSyncKeyframe("video_stalled");
      }
      lastPlaybackSample = now;
      videoBytes = drawnFrames = decodedFrames = discardedFrames = decodeSamples = decodeTotalMs = 0;
    }, 1_000);

    /**
     * Asks the host for a clean reference.
     *
     * `lastGoodFrameId` names the newest frame this viewer can still decode.
     * Naming one lets the host answer with an intra-refresh wave, which costs a
     * few bits per frame; passing `null` means "no usable reference" and buys a
     * full IDR, which is a keyframe-sized burst. Only a decoder that has been
     * rebuilt is in that second state.
     */
    const requestSyncKeyframe = (reason: string, lastGoodFrameId: number | null = null) => {
      const now = performance.now();
      // An IDR needs RTT + encode + transfer to land; re-asking sooner only stacks more IDRs.
      const cooldown = awaitingKeyframe && lastGoodFrameId === null
        ? Math.min(1000, Math.max(500, 2 * (watchdogNetwork.current.pingMs || 100) + 150))
        : KEYFRAME_REQUEST_COOLDOWN_MS;
      if (now - lastKeyframeReqMs < cooldown) {
        return;
      }
      lastKeyframeReqMs = now;
      void invoke("request_keyframe", { reason, lastGoodFrameId }).catch(() => {});
    };

    const clearPendingFrames = () => {
      awaitingKeyframe = true;
      lastSubmittedFrame = null;
      decoderHealth.reset();
      decodeSubmittedAt.clear();
      // A frame decoded for the previous reference chain must never be shown
      // after a reset.
      presenter.discard();
    };

    const closeDecoder = () => {
      const previous = decoder;
      decoder = null;
      activeDecoderConfig = null;
      activeCodecByte = 0;
      clearPendingFrames();
      if (previous && previous.state !== "closed") previous.close();
    };

    webviewDecoderReset.current = () => {
      closeDecoder();
      receivedFirstFrame = false;
      setPlayback(null);
      setHasFirstFrame(false);
      // Earlier requests fed the native decoder; this one must not wait out their cooldown.
      lastKeyframeReqMs = -Infinity;
      requestSyncKeyframe("native_video_fallback");
    };

    const resetDecoder = () => {
      clearPendingFrames();
      try {
        if (decoder?.state === "configured") decoder.reset();
      } catch {
        closeDecoder();
      }
    };

    const recoverOnVisible = () => {
      // A frame decoded just before the tab was hidden must not surface on the
      // way back: it would show a stale picture for a refresh.
      if (document.hidden) presenter.discard();
      if (!nativeVideoRef.current && !document.hidden && awaitingKeyframe)
        requestSyncKeyframe("viewer_visible");
    };
    document.addEventListener("visibilitychange", recoverOnVisible);

    const handleDecodeFailure = (codec: number, reason: string) => {
      const failures = (decodeFailures.get(codec) ?? 0) + 1;
      decodeFailures.set(codec, failures);
      if (codec === CODEC_H264 && failures === 3) {
        // Two consecutive errors can be a transient (a driver reset while the
        // display mode changes, a GPU handoff). Downgrading to software decode
        // on that is a permanent latency increase for the rest of the session,
        // so it takes three.
        h264Config = { ...h264Config, hardwareAcceleration: "prefer-software" };
      }
      // Software decode failing too means the system has no H.264 decoder at all.
      if (codec === CODEC_H264 && failures >= 6) setStreamNotice(NO_DECODER_NOTICE);
      if (codec === CODEC_AV1 && failures >= 2) {
        if (rejectedCodecs.has(codec)) return;
        rejectedCodecs.add(codec);
        setStreamNotice("AV1 isn’t working on this device. Switching codec…");
        void reportCapabilities(false).then(() => requestSyncKeyframe(reason)).catch(() => {
          setStreamNotice("Couldn’t switch away from AV1. Reconnect to retry.");
        });
        return;
      }
      if (isHevc(codec) && failures >= 2) {
        if (rejectedCodecs.has(codec)) return;
        rejectedCodecs.add(codec);
        if (codec === CODEC_HEVC) rejectedCodecs.add(CODEC_HEVC_MAIN10);
        setStreamNotice("Switching to a compatible video codec…");
        void reportCapabilities(false).then(() => requestSyncKeyframe(reason)).catch(() => {
          setStreamNotice("Couldn’t request a compatible video codec. Reconnect to retry.");
        });
        return;
      }
      requestSyncKeyframe(reason);
    };

    const configFor = (codecByte: number, size: VideoSize | null, fullChroma: string | null): VideoDecoderConfig | null => {
      if (codecByte === CODEC_H264) return h264Config;
      if (codecByte === CODEC_AV1) return av1Config;
      const hevc = codecByte === CODEC_HEVC_444
        ? hevc444Config && { ...hevc444Config, codec: fullChroma ?? hevc444Config.codec }
        : codecByte === CODEC_HEVC_MAIN10 ? hevcMain10Config : isHevc(codecByte) ? hevcConfig : null;
      return hevc && size
        ? {
            ...hevc,
            codedWidth: size.width,
            codedHeight: size.height,
            displayAspectWidth: size.width,
            displayAspectHeight: size.height,
          }
        : hevc;
    };

    decodeStill.current = async (bytes) => {
      const codecByte = bytes[12];
      const data = bytes.subarray(HEADER_SIZE_BYTES);
      const size = isHevc(codecByte) ? hevcSequence(data) : null;
      const config = configFor(codecByte, size, size?.chroma === 3 ? size.codec : null);
      if (!config || typeof VideoDecoder === "undefined") throw new Error("This device can’t save a picture of this stream.");
      const canvas = document.createElement("canvas");
      let problem: unknown = new Error("The picture could not be decoded.");
      const still = new VideoDecoder({
        output: (frame) => {
          canvas.width = frame.displayWidth;
          canvas.height = frame.displayHeight;
          canvas.getContext("2d")?.drawImage(frame, 0, 0);
          frame.close();
          problem = null;
        },
        error: (error) => { problem = error; },
      });
      try {
        still.configure(config);
        still.decode(new EncodedVideoChunk({ type: "key", timestamp: 0, data }));
        await still.flush().catch(() => {});
      } finally {
        if (still.state !== "closed") still.close();
      }
      if (problem) throw problem;
      return new Promise((resolve, reject) => canvas.toBlob((blob) => blob ? resolve(blob) : reject(new Error("The picture could not be saved.")), "image/png"));
    };

    const ensureDecoderForCodec = (codecByte: number): VideoDecoder | null => {
      if (rejectedCodecs.has(codecByte)) return null;
      if (typeof VideoDecoder === "undefined") {
        setStreamNotice("This device can’t decode video in the app. Update the system WebView.");
        return null;
      }
      if (decoder && activeDecoderConfig && activeCodecByte === codecByte) {
        try {
          if (decoder.state === "unconfigured") decoder.configure(activeDecoderConfig);
          if (decoder.state === "configured") return decoder;
        } catch {
          closeDecoder();
        }
      }

      const config = configFor(codecByte, hevcSize, fullChromaCodec);
      if (!config) {
        handleDecodeFailure(codecByte, "unsupported_codec");
        return null;
      }

      closeDecoder();

      const instance = new VideoDecoder({
        output: (frame: VideoFrame) => {
          if (cancelled || decoder !== instance) {
            frame.close();
            return;
          }
          decodedFrames++;
          const submittedAt = decodeSubmittedAt.get(frame.timestamp);
          if (submittedAt !== undefined) {
            const deltaMs = Math.max(0.05, performance.now() - submittedAt);
            emaDecodeMs = emaDecodeMs === null ? deltaMs : emaDecodeMs * 0.85 + deltaMs * 0.15;
            decodeSamples++;
            decodeTotalMs += deltaMs;
            decodeSubmittedAt.delete(frame.timestamp);
          }
          decodeFailures.delete(codecByte);
          decoderHealth.noteProgress(performance.now());
          // The presenter owns the frame now: it is closed after the refresh
          // it is drawn on, or immediately when a newer frame supersedes it.
          presenter.submit(frame);
        },
        error: () => {
          if (decoder !== instance) return;
          closeDecoder();
          handleDecodeFailure(codecByte, "webcodecs_decode_error");
        },
      });

      try {
        instance.configure(config);
        decoder = instance;
        activeDecoderConfig = config;
        activeCodecByte = codecByte;
        awaitingKeyframe = true;
        return decoder;
      } catch {
        try {
          instance.close();
        } catch {
          // Ignore an already-closed decoder.
        }
        handleDecodeFailure(codecByte, "codec_configure_failed");
        return null;
      }
    };

    const startPipeline = async () => {
      const [fullChroma, main10, hevc, h264, av1, measuredRefreshHz] = await Promise.all([
        // Linux viewers take H.264 only: GStreamer often claims HEVC/AV1 and then fails to decode them.
        LINUX_DESKTOP ? null : probeDecoder(HEVC_444_CANDIDATES),
        LINUX_DESKTOP ? null : probeDecoder(HEVC_MAIN10_CANDIDATE_STRINGS),
        LINUX_DESKTOP ? null : probeDecoder(HEVC_CANDIDATE_STRINGS),
        probeDecoder(H264_CANDIDATE_STRINGS),
        LINUX_DESKTOP ? null : av1HardwareDecodeAvailable().then((hardware) =>
          hardware ? probeDecoder(AV1_CANDIDATE_STRINGS) : null,
        ),
        measureRefreshHz(),
      ]);
      if (cancelled) {
        return;
      }
      // Measured next to the decoder probes so the host can pace the encoder at
      // the rate this display can actually present.
      // Windows knows the real rate; a busy start can make a 144 Hz screen measure as 60 or 72.
      refreshHz = (await screenHz()) || measuredRefreshHz;
      if (cancelled) return;

      av1Config = av1;
      hevcConfig = hevc;
      hevc444Config = fullChroma;
      hevcMain10Config = main10;
      if (h264) h264Config = h264;

      void reportCapabilities(isAndroid).catch(() => {});
      if (!isAndroid && !hevc && !h264) {
        setStreamNotice(NO_DECODER_NOTICE);
      }

      const onFrame = new Channel<ArrayBuffer>();
      frameChannelId = onFrame.id;
      const processFrame = (payload: ArrayBuffer) => {
        if (cancelled) {
          return;
        }
        const bytes = normalizeBinaryFrame(payload);
        if (!bytes || bytes.byteLength <= HEADER_SIZE_BYTES) {
          return;
        }

        const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
        const frameId = view.getUint32(0, false);
        const tsUs = Number(view.getBigUint64(4, false));
        const codecByte = bytes[12];
        const isKeyframe = bytes[13] === 1;
        const codecLabel =
          codecByte === CODEC_AV1
            ? "AV1"
            : codecByte === CODEC_H264
              ? "H.264"
              : codecByte === CODEC_HEVC_MAIN10
                ? "H.265 10-bit"
                : codecByte === CODEC_HEVC_444
                  ? "H.265 4:4:4"
                  : "H.265";
        // Re-rendering the overlay on every frame is pure main-thread cost at
        // 60-144 FPS; only an actual codec change needs a repaint.
        if (codecLabel !== lastCodecLabel) {
          lastCodecLabel = codecLabel;
          setActiveCodecLabel(codecLabel);
        }

        const annexBPayload = bytes.subarray(HEADER_SIZE_BYTES);
        videoBytes += annexBPayload.byteLength;

        if (isKeyframe && isHevc(codecByte)) {
          const size = hevcSequence(annexBPayload);
          if (codecByte === CODEC_HEVC_444 && size?.chroma === 3) {
            if (fullChromaCodec && fullChromaCodec !== size.codec) closeDecoder();
            fullChromaCodec = size.codec;
          }
          if (size && (size.width !== hevcSize?.width || size.height !== hevcSize.height)) {
            hevcSize = size;
            if (isHevc(activeCodecByte)) closeDecoder();
          }
        }

        const gap = lastSubmittedFrame !== null && ((lastSubmittedFrame + 1) >>> 0) !== frameId;
        const now = performance.now();
        // Backlog is only a problem when the decoder is no longer keeping up,
        // and only a genuine stall justifies tearing down the reference chain.
        // A three-frame queue is what a burst of datagrams looks like.
        const verdict = decoderHealth.evaluate(decoder?.decodeQueueSize ?? 0, now);
        if (verdict.action === "reset") {
          resetDecoder();
        } else if (gap && !isKeyframe) {
          resetDecoder();
          requestSyncKeyframe("frame_loss");
        }

        const activeDecoder = ensureDecoderForCodec(codecByte);
        if (!activeDecoder) {
          return;
        }

        if (awaitingKeyframe) {
          if (!isKeyframe) {
            discardedFrames++;
            // Nothing in this decoder can be decoded until a keyframe lands, so
            // this request must be for an IDR, not a refresh wave.
            requestSyncKeyframe(
              verdict.reason ? `decoder_${verdict.reason}` : "awaiting_sync_frame",
            );
            return;
          }
          awaitingKeyframe = false;
          // The outstanding IDR landed: a fresh loss must be able to ask at once.
          lastKeyframeReqMs = -Infinity;
        }

        try {
          if (decodeSubmittedAt.size >= 64) {
            const oldest = decodeSubmittedAt.keys().next();
            if (!oldest.done) decodeSubmittedAt.delete(oldest.value);
          }
          decodeSubmittedAt.set(tsUs, performance.now());
          activeDecoder.decode(
            new EncodedVideoChunk({
              type: isKeyframe ? "key" : "delta",
              timestamp: tsUs,
              data: annexBPayload,
            }),
          );
          lastSubmittedFrame = frameId;
        } catch {
          closeDecoder();
          handleDecodeFailure(codecByte, "chunk_decode_exception");
        }
      };

      onFrame.onmessage = (payload) => {
        try {
          processFrame(payload);
        } finally {
          // IPC delivery and the decoder run independently. DecoderHealth
          // bounds the fallback queue and requests a fresh reference on stalls.
          if (!cancelled) {
            void invoke("acknowledge_stream_frame", { channelId: onFrame.id }).catch(() => {});
          }
        }
      };

      try {
        await invoke("subscribe_stream_frames", { onFrame });
        if (cancelled) {
          void invoke("unsubscribe_stream_frames", { channelId: onFrame.id }).catch(() => {});
        } else {
          subscribed = true;
        }
      } catch (error) {
        if (!cancelled) setStreamNotice(`Viewer could not open the video channel. ${String(error)}`);
      }
    };

    void startPipeline();

    return () => {
      cancelled = true;
      if (frameChannelId !== undefined) {
        void invoke("unsubscribe_stream_frames", { channelId: frameChannelId }).catch(() => {});
      }
      webviewDecoderReset.current = null;
      document.removeEventListener("visibilitychange", recoverOnVisible);
      window.clearInterval(playbackTimer);
      window.clearInterval(screenTimer);
      presenter.dispose();
      closeDecoder();
    };
  }, []);

  // Movement goes out the moment it happens, one call at a time; what arrives meanwhile is
  // added up for the next call. Fractions of a count wait for the next event.
  type MouseMotion = Extract<RemoteInputPayload, { kind: "mouse_move_abs" | "mouse_move_rel" }>;
  const relativeMotion = useRef(new RelativeMotion());
  const [mouseLockKind, setMouseLockKind] = useState<LockKind | null>(null);
  const mouseSender = useRef<MotionSender<MouseMotion> | null>(null);
  mouseSender.current ??= new MotionSender<MouseMotion>(
    (input) => {
      const locked = document.pointerLockElement === canvasRef.current && canvasRef.current !== null;
      // Movement from before a lock change belongs to the other mode.
      if (locked !== (input.kind === "mouse_move_rel")) return Promise.resolve();
      return dispatchRemoteInput(input);
    },
    (queued, next) =>
      queued.kind === "mouse_move_rel" && next.kind === "mouse_move_rel"
        ? { ...next, dx: queued.dx + next.dx, dy: queued.dy + next.dy }
        : next,
  );
  /** A press or release lands where the movement before it ended. */
  const sendMouseButton = useCallback((button: number, pressed: boolean) => {
    void dispatchRemoteInput({ kind: "mouse_button", button, pressed }, true, mouseSender.current!.flush());
  }, []);
  const pushPointerPosition = useCallback((canvas: HTMLCanvasElement, clientX: number, clientY: number) => {
    const coords = mapCanvasPointerNormalized(canvas, clientX, clientY, true);
    if (coords) mouseSender.current!.push({ kind: "mouse_move_abs", xNorm: coords.xNorm, yNorm: coords.yNorm });
  }, []);
  const [mouseSpeed, setMouseSpeed] = useState(() => readMouseSpeed(localStorage.getItem("vmax.mouse-speed")));
  relativeMotion.current.speed = mouseSpeed / 100;
  const [reverseScroll, setReverseScroll] = useState(() => localStorage.getItem("vmax.reverse-scroll") === "1");
  const clearMouseMotion = useCallback(() => {
    mouseSender.current!.clear();
    relativeMotion.current.reset();
  }, []);
  const pushRelativeMotion = useCallback((movementX: number, movementY: number) => {
    relativeMotion.current.add(...unturnMotion(movementX, movementY, turnRef.current));
    const delta = relativeMotion.current.take();
    if (delta) mouseSender.current!.push({ kind: "mouse_move_rel", ...delta });
  }, []);
  const startLock = useCallback(async (canvas: HTMLCanvasElement) => {
    clearMouseMotion();
    const kind = await lockPointer(canvas);
    relativeMotion.current.scale = countsPerUnit(kind, window.devicePixelRatio);
    relativeMotion.current.reset();
    setMouseLockKind(kind);
    return kind;
  }, [clearMouseMotion]);
  // pointermove waits for the next screen refresh; pointerrawupdate comes straight from the mouse.
  const rawUpdates = useRef(false);
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || !connected || inputBlocked) return;
    let sentAt = 0;
    const onRaw = (event: Event) => {
      const pointer = event as PointerEvent;
      if (pointer.pointerType !== "mouse") return;
      if (document.pointerLockElement !== canvas) {
        // Positions replace each other, so 250 a second is plenty; pointermove sends the last one.
        if (pointer.timeStamp - sentAt < 4) return;
        sentAt = pointer.timeStamp;
        pushPointerPosition(canvas, pointer.clientX, pointer.clientY);
        return;
      }
      rawUpdates.current = true;
      pushRelativeMotion(pointer.movementX, pointer.movementY);
    };
    canvas.addEventListener("pointerrawupdate", onRaw);
    return () => {
      canvas.removeEventListener("pointerrawupdate", onRaw);
      rawUpdates.current = false;
    };
  }, [connected, inputBlocked, pushRelativeMotion, pushPointerPosition]);
  useEffect(() => {
    if (!pointerLocked) setMouseLockKind(null);
  }, [pointerLocked]);

  useEffect(() => {
    if (!connected || inputBlocked) return;
    const pressedScancodes = new Set<number>();

    const onKeyDown = (event: KeyboardEvent) => {
      // A working capture hook swallows keys, so a key here means Windows dropped the hook.
      if (windowsClient && keyboardCaptured.current) {
        releaseKeyboardCapture();
        void captureShortcuts();
      }
      // On Linux the keys still arrive here, so the release shortcut and double Esc are checked here.
      if (linuxClient && keyboardCaptured.current) {
        const doubleEscape = event.code === "Escape" && !event.repeat
          && event.timeStamp - lastCapturedEscape.current < 400;
        if (event.code === "Escape" && !event.repeat) lastCapturedEscape.current = event.timeStamp;
        if (doubleEscape || (event.ctrlKey && event.altKey && event.code === releaseKeyRef.current)) {
          event.preventDefault();
          releaseHeldKeys();
          keptByUser.current = true;
          releaseKeyboardCapture();
          return;
        }
      }
      // A phone has no Esc that ends a capture, so the release shortcut does.
      if (androidClient && event.ctrlKey && event.altKey && event.code === releaseKeyRef.current) {
        event.preventDefault();
        releaseHeldKeys();
        setAndroidCapture(false);
        return;
      }
      if (isLocalSystemKey(event) && !(linuxClient && keyboardCaptured.current)) {
        releaseHeldKeys();
        return;
      }
      if (
        settingsOpenRef.current ||
        event.target === keyboardRef.current ||
        (event.target instanceof Element && event.target.closest("[data-stream-controls]"))
      ) {
        return;
      }
      const scanCode = keyboardCodeToAtScancode(event.code);
      if (scanCode === null) {
        return;
      }
      event.preventDefault();
      pressedScancodes.add(scanCode);
      dispatchRemoteInput({
        kind: "key",
        scanCode,
        pressed: true,
        modifiers: extractModifierMask(event),
      });
    };

    const onKeyUp = (event: KeyboardEvent) => {
      const scanCode = keyboardCodeToAtScancode(event.code);
      if (scanCode === null || !pressedScancodes.has(scanCode)) {
        return;
      }
      if (!isLocalSystemKey(event) || keyboardCaptured.current) event.preventDefault();
      pressedScancodes.delete(scanCode);
      dispatchRemoteInput({
        kind: "key",
        scanCode,
        pressed: false,
        modifiers: extractModifierMask(event),
      });
    };

    function releaseHeldKeys() {
      if (pressedScancodes.size === 0) {
        return;
      }
      for (const scanCode of pressedScancodes) {
        dispatchRemoteInput({
          kind: "key",
          scanCode,
          pressed: false,
          modifiers: 0,
        });
      }
      pressedScancodes.clear();
    }

    const onBlur = () => {
      releaseHeldKeys();
      releaseMouse();
      releaseKeyboardCapture();
      if (document.pointerLockElement && document.pointerLockElement === canvasRef.current) {
        document.exitPointerLock();
      }
    };

    const onMouseUp = (event: MouseEvent) => {
      if (pressedMouse.current.delete(event.button)) {
        sendMouseButton(event.button, false);
      }
    };

    const releaseOnHidden = () => {
      if (!document.hidden) return;
      holdModifiers([]);
      onBlur();
    };
    const releaseOnUnlock = () => {
      if (document.pointerLockElement !== canvasRef.current) {
        if (keepHeldOnUnlock.current) {
          keepHeldOnUnlock.current = false;
          return;
        }
        releaseHeldKeys();
        releaseMouse();
      }
    };
    document.addEventListener("pointerlockchange", releaseOnUnlock);
    document.addEventListener("visibilitychange", releaseOnHidden);
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("keyup", onKeyUp);
    window.addEventListener("blur", onBlur);
    window.addEventListener("mouseup", onMouseUp, true);
    return () => {
      document.removeEventListener("pointerlockchange", releaseOnUnlock);
      document.removeEventListener("visibilitychange", releaseOnHidden);
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("keyup", onKeyUp);
      window.removeEventListener("blur", onBlur);
      window.removeEventListener("mouseup", onMouseUp, true);
      onBlur();
    };
  }, [connected, inputBlocked, releaseKeyboardCapture, releaseMouse, sendMouseButton, holdModifiers, setAndroidCapture]);

  useEffect(() => {
    if (!connected || inputBlocked) clearMouseMotion();
    return clearMouseMotion;
  }, [connected, inputBlocked, clearMouseMotion]);

  const pointOnStream = useCallback((x: number, y: number) =>
    canvasRef.current ? mapCanvasPointerNormalized(canvasRef.current, x, y, true) : null, []);
  const pen = usePen(connected && !inputBlocked && !pointerLocked && !drawing && social.features.pen, pointOnStream);

  const handleCanvasPointerMove = (event: ReactPointerEvent<HTMLCanvasElement>) => {
    if (pen.take(event)) return;
    if (event.pointerType === "touch") {
      desktopTouch.move(event);
      return;
    }
    if (!connected || inputBlocked) {
      return;
    }
    const canvas = canvasRef.current;
    if (!canvas) {
      return;
    }

    if (document.pointerLockElement === canvas) {
      // Already sent by pointerrawupdate, which is faster.
      if (!rawUpdates.current) pushRelativeMotion(event.movementX, event.movementY);
      return;
    }

    pushPointerPosition(canvas, event.clientX, event.clientY);
  };

  /** While the host gets the mouse, its right button opens our own menu only with Ctrl+Shift. */
  const asksForMenu = (event: { button: number; ctrlKey: boolean; shiftKey: boolean }) => event.button === 2 && event.ctrlKey && event.shiftKey;

  const handleCanvasPointerDown = (event: ReactPointerEvent<HTMLCanvasElement>) => {
    setOverlayVisible(false);
    if (asksForMenu(event)) return;
    if (pen.take(event)) return;
    if (event.pointerType === "touch") {
      // On a Windows touch-screen PC a tap, like a click, sends Alt+Tab and Win to the host.
      keptByUser.current = false;
      if (!touchFirst) void captureShortcuts();
      if (desktopTouchEnabled && mouseMode === "direct") {
        const point = mapCanvasPointerNormalized(
          event.currentTarget,
          event.clientX,
          event.clientY,
        );
        if (point) showTouchCursor(point);
      }
      desktopTouch.down(event);
      return;
    }
    if (inputBlocked) {
      return;
    }
    const canvas = canvasRef.current;
    keptByUser.current = false;
    void captureShortcuts();
    if (androidClient && event.pointerType === "mouse" && remoteCursorHidden.current && !pointerLocked) {
      autoLocked.current = true;
      setAndroidCapture(true);
      return;
    }
    if (canvas && remoteCursorHidden.current && document.pointerLockElement !== canvas) {
      autoLocked.current = true;
      canvas.focus({ preventScroll: true });
      // Where lock is unavailable the host still turns positions into movement.
      void startLock(canvas).catch(() => { autoLocked.current = false; });
      return;
    }
    if (canvas && document.pointerLockElement !== canvas) clearMouseMotion();
    if (canvas && document.pointerLockElement !== canvas) {
      canvas.focus({ preventScroll: true });
      const coords = mapCanvasPointerNormalized(canvas, event.clientX, event.clientY, true);
      if (coords) {
        dispatchRemoteInput({
          kind: "mouse_move_abs",
          xNorm: coords.xNorm,
          yNorm: coords.yNorm,
        }, true);
      }
    }
    if (document.pointerLockElement !== canvas) {
      event.currentTarget.setPointerCapture(event.pointerId);
    }
  };

  const handleMouseDown = (event: ReactMouseEvent<HTMLCanvasElement>) => {
    const nativeEvent = event.nativeEvent as MouseEvent & {
      sourceCapabilities?: { firesTouchEvents?: boolean };
    };
    if (nativeEvent.sourceCapabilities?.firesTouchEvents) return;
    if (!connected || inputBlocked || event.button < 0 || event.button > 4 || asksForMenu(event)) return;
    event.preventDefault();
    pressedMouse.current.add(event.button);
    sendMouseButton(event.button, true);
  };

  const handleCanvasPointerUp = (event: ReactPointerEvent<HTMLCanvasElement>) => {
    if (pen.take(event)) return;
    if (event.pointerType === "touch") {
      desktopTouch.end(event);
      return;
    }
  };

  const handleCanvasWheel = useCallback(
    (event: ReactWheelEvent<HTMLCanvasElement>) => {
      if (inputBlocked) {
        return;
      }
      const scale = event.deltaMode === 1 ? 40 : 1.2;
      const way = reverseScroll ? -1 : 1;
      const clampI16 = (v: number) => Math.max(-32768, Math.min(32767, Math.round(v)));
      // wheelDelta is 120 a notch everywhere. deltaY shrinks with Windows' display scaling and
      // scroll lines, and games ignore less than a whole notch.
      const native = event.nativeEvent as WheelEvent & { wheelDeltaX?: number; wheelDeltaY?: number };
      const deltaX = clampI16(way * (native.wheelDeltaX ? -native.wheelDeltaX : event.deltaX * scale));
      const deltaY = clampI16(way * (native.wheelDeltaY ? -native.wheelDeltaY : event.deltaY * scale));
      if (deltaX !== 0 || deltaY !== 0) {
        dispatchRemoteInput({
          kind: "mouse_wheel",
          deltaX,
          deltaY,
        });
      }
    },
    [inputBlocked, reverseScroll],
  );

  const handleTogglePointerLock = async () => {
    const canvas = canvasRef.current;
    if (!canvas || inputBlocked) {
      return;
    }
    if (androidClient) {
      setOverlayVisible(false);
      setAndroidCapture(!pointerLocked);
      return;
    }
    if (document.pointerLockElement === canvas) {
      document.exitPointerLock?.();
    } else {
      setPointerLockError("");
      canvas.focus({ preventScroll: true });
      setOverlayVisible(false);
      try {
        await startLock(canvas);
      } catch {
        setPointerLockError("Mouse lock failed. Click the stream and try again.");
        return;
      }
      // Without capture the browser takes the first Esc to end the lock and the game never sees it.
      await captureShortcuts();
    }
  };

  /** Changes the settings of the game in use. */
  function keepForGame(change: Partial<GameProfile>, name = game) {
    if (!name) return;
    const now = profiles[name] ?? { layout: controllerLayout, mbps: bitrateLimit >= MAX_STREAM_BITRATE_MBPS ? null : bitrateLimit, fps: fpsLimit };
    const next = { ...profiles, [name]: { ...now, ...change } };
    setProfiles(next);
    storeProfiles(next);
  }

  function chooseGame(name: string | null) {
    if (name === game) return;
    if (!game) beforeGame.current = { mbps: bitrateLimit, fps: fpsLimit };
    const { layout, mbps, fps } = name ? profiles[name] : { layout: loadControllerLayout(), ...beforeGame.current };
    setGame(name);
    setControllerLayout(layout);
    setFpsLimit(fps);
    const limit = Math.min(mbps ?? MAX_STREAM_BITRATE_MBPS, MAX_STREAM_BITRATE_MBPS);
    if (limit !== bitrateLimit) void askForBitrate(limit);
  }

  function forgetGame(name: string) {
    chooseGame(null);
    const { [name]: _, ...rest } = profiles;
    setProfiles(rest);
    storeProfiles(rest);
  }

  // The host started a game from the Games list: its settings come with it.
  const startGameSettings = useRef<(name: string) => void>(() => {});
  startGameSettings.current = (name) => {
    const known = profileFor(profiles, name);
    if (!known || known === game) return;
    chooseGame(known);
    onNotice(`Using your settings for ${known}`);
  };
  useEffect(() => { if (social.playing) startGameSettings.current(social.playing); }, [social.playing]);

  async function saveScreenshot() {
    setSavingPicture(true);
    try {
      const bytes = normalizeBinaryFrame(await invoke("whole_picture"));
      if (!bytes || !decodeStill.current) throw new Error("No picture arrived. Try again.");
      const png = await toBase64(await decodeStill.current(bytes));
      onNotice(`Saved to ${await invoke<string>("save_screenshot", { png })}`);
    } catch (error) {
      onNotice(`No screenshot: ${error instanceof Error ? error.message : String(error)}`);
    } finally {
      setSavingPicture(false);
    }
  }

  async function toggleRecording() {
    try {
      // The notice with the file's place comes once it is written.
      if (recording) return await invoke("stop_recording");
      await invoke("start_recording");
      setRecording(true);
      onNotice("Recording on this device.");
    } catch (error) {
      onNotice(`Not recording: ${String(error)}`);
    }
  }

  const drawingFailed = useCallback((error: unknown) => {
    setDrawing(false);
    onNotice(`Can’t draw: ${String(error)}`);
  }, [onNotice]);

  function rotate() {
    if (!androidClient) {
      setTurn((turn + 1) % 4);
      return;
    }
    setUpright(!upright);
    void invoke("set_stream_upright", { active: !upright }).catch((error) => onNotice(String(error)));
  }

  // Native video on Linux is under the page, where another page would cover it. Android has its own small window.
  const canShrink = connected && !androidClient && !(linuxClient && nativeVideo);
  useEffect(() => { if (mini && linuxClient && nativeVideo) onMini(false); }, [mini, linuxClient, nativeVideo, onMini]);

  const actions: Action[] = [
    { label: "Take a screenshot", short: "Screenshot", icon: <Camera size={18} className="shrink-0" />, disabled: savingPicture || !hasFirstFrame, run: () => void saveScreenshot() },
    { label: recording ? "Stop recording" : "Record the stream", short: recording ? "Stop recording" : "Record", pressed: recording, icon: recording ? <Square size={17} /> : <Circle size={18} />, run: () => void toggleRecording() },
    ...social.features.draw ? [{ label: "Draw on the host’s screen", short: "Draw", pressed: drawing, icon: <Pencil size={18} />, run: () => {
      if (document.pointerLockElement) document.exitPointerLock();
      setDrawing(!drawing);
      closeOverlay();
    } }] : [],
    { label: "Type this device’s copied text on the host, where pasting does not work", short: "Type text", icon: <ClipboardPaste size={18} />, run: () => {
      closeOverlay();
      void invoke("type_clipboard").catch((error) => onNotice(String(error)));
    } },
    // The Linux player has no way to turn its picture.
    ...linuxClient && nativeVideo ? [] : [{ label: androidClient ? "Turn the phone" : "Rotate the picture", short: turn ? `Rotated ${turn * 90}°` : "Rotate",
      pressed: androidClient ? upright : turn > 0, disabled: spanning, icon: <RotateCw size={18} />, run: rotate }],
    ...canShrink ? [{ label: "Mini-player: the picture stays in the corner while you use Desklasso", short: "Mini-player", icon: <PictureInPicture2 size={18} />, run: () => {
      closeOverlay();
      if (document.pointerLockElement) document.exitPointerLock();
      onMini(true);
    } }] : [],
    ...androidClient ? [{ label: "Small window", short: "Small window", icon: <PictureInPicture2 size={18} />, run: () => {
      closeOverlay();
      void invoke("enter_small_window").catch((error) => onNotice(String(error)));
    } }] : [],
    ...fullscreen !== undefined && onToggleFullscreen ? [{ label: fullscreen ? "Exit fullscreen" : "Fullscreen", short: fullscreen ? "Windowed" : "Fullscreen",
      disabled: spanning, icon: fullscreen ? <Minimize size={18} /> : <Maximize size={18} />, run: onToggleFullscreen }] : [],
  ];

  const tiles = (list: Action[]) => (
    <div className="stream-tile-grid">
      {list.map(({ label, short, icon, pressed, disabled, run }) => (
        <button key={label} type="button" className="vmax-secondary stream-tile" title={label} disabled={disabled} aria-pressed={pressed} onClick={run}>
          {icon}<span>{short}</span>
        </button>
      ))}
    </div>
  );

  async function chooseBitrate(mbps: number) {
    keepForGame({ mbps: mbps >= MAX_STREAM_BITRATE_MBPS ? null : mbps });
    await askForBitrate(mbps);
  }

  async function askForBitrate(mbps: number) {
    setBitrateLimit(mbps);
    setBitrateFeedback(null);
    try {
      await invoke("set_stream_bitrate_limit", { mbps });
      setBitrateFeedback(mbps >= MAX_STREAM_BITRATE_MBPS ? "Back to the host’s limit." : `Asked the host for at most ${mbps} Mbps.`);
    } catch (error) {
      setBitrateFeedback(String(error));
    }
  }

  /**
   * Builds and copies the plain-text diagnostics block. Everything it reports
   * is what the user is already looking at in this panel, plus the encoder
   * report the host attaches to the pipeline label.
   */
  async function streamDiagnostics() {
    const [version, natType] = await Promise.all([
      getVersion().catch(() => null),
      invoke<string>("nat_type").catch(() => null),
    ]);
    const canvas = canvasRef.current;
    const report = buildDiagnosticsReport(
      {
        pipelineLabel: parsecFormatString,
        codec: shownCodecLabel,
        requestedResolution: resolution,
        decodedWidth: streamSize?.w ?? dims.width,
        decodedHeight: streamSize?.h ?? dims.height,
        displayWidth: canvas?.clientWidth,
        displayHeight: canvas?.clientHeight,
        fps: displayFps ?? null,
        bitrateMbps: displayBitrateMbps,
        bitrateCapMbps: bitrateLimit >= MAX_STREAM_BITRATE_MBPS ? null : bitrateLimit,
        hostTargetMbps: hostTargetBps ? hostTargetBps / 1_000_000 : null,
        rttMs: pingMs,
        networkMs: displayNetworkMs,
        packetLossPct,
        jitterMs,
        natType,
        drops: {
          "lost": droppedFrames,
          "not drawn": playback?.superseded,
          "repaired": fecRecoveredShards,
          "missing": udpMissingDataPackets,
          "ring full": udpReceiveRingDrops,
        },
        decodeMs: displayDecodeMs,
        encodeMs: displayEncodeMs,
        captureMs: displayCaptureMs,
        smoothingMs: displaySmoothingMs,
        renderMs: displayRenderMs,
        totalMs: displayPipelineMs,
        keyframesPerMinute,
        presentIntervalMs: playback?.intervalMs ?? null,
        presentJitterMs: playback?.jitterMs ?? null,
        supersededFrames: playback?.superseded ?? null,
        transport: pathLabel,
        relayReason: pathLabel === "RELAY" ? relayReason ?? null : null,
        qos,
        nativePath: nativeVideo,
        nativeProblem,
        sharpness: viewerSharpness,
      },
      {
        version,
        userAgent: typeof navigator !== "undefined" ? navigator.userAgent : undefined,
        platform: typeof navigator !== "undefined" ? navigator.platform : undefined,
        devicePixelRatio: typeof window !== "undefined" ? window.devicePixelRatio : undefined,
      },
    );
    const history = problems.map((problem) => `  ${problem.at.toLocaleTimeString()}  ${problem.label}, ${problem.seconds} s: ${problem.text}`);
    return `${report}\n[session]\n${sessionReport(session.current)}\n\nRecent problems\n${history.join("\n") || "  none"}\n`;
  }

  const hideCursor = !watching && (!hardwareCursor || pointerLocked);
  const touchButton = "vmax-secondary inline-flex w-full items-center justify-center gap-2";
  const pathLabel = connectionPathLabel(connectionPath, relayed);
  const pathWhy = connectionPathWhy(connectionPath, relayed, activePeerAddr, relayReason);
  const screensOpen = !!hostScreens && (hostScreens.can_switch || hostScreens.can_ask);
  // Fingers need the controls first, a PC has its own keyboard and mouse.
  const panelTabs = touchFirst ? [...PANEL_TABS].reverse() : PANEL_TABS;

  // Latency parts, in ms with two decimals.
  const displayDecodeMs =
    (nativeVideo ? null : playback?.decodeMs) ?? (parsecTelemetry && parsecTelemetry.decodeMs > 0 ? parsecTelemetry.decodeMs : null);
  const displayEncodeMs =
    hostEncodeMs ?? (parsecTelemetry && parsecTelemetry.encodeMs > 0 ? parsecTelemetry.encodeMs : null);
  const displayNetworkMs =
    parsecTelemetry && parsecTelemetry.networkMs > 0
      ? parsecTelemetry.networkMs
      : pingMs > 0
        ? pingMs / 2.0
        : null;
  const measured = (value?: number | null) => (value ? value : null);
  const displayCaptureMs = measured(parsecTelemetry?.captureMs);
  const displaySmoothingMs = nativeVideo ? measured(parsecTelemetry?.smoothingMs) : null;
  const displayRenderMs = measured(nativeVideo ? parsecTelemetry?.renderMs : playback?.renderMs);
  const displayPipelineMs = totalDelay(
    [displayEncodeMs, displayNetworkMs, displayDecodeMs],
    [displayCaptureMs, displaySmoothingMs, displayRenderMs],
  );
  const delayTitle = "From reading the host's screen to drawing the picture here, added up. The network part is half the ping. The wait for the monitor itself is not in it, and parts shown as — under All measurements are not counted.";
  const displayBitrateMbps =
    networkBitrateMbps ?? parsecTelemetry?.bitrateMbps ?? playback?.videoMbps ?? 0;
  const displayWidth = streamSize?.w ?? dims.width;
  const displayHeight = streamSize?.h ?? dims.height;
  // Native decoders never pass frames through the page, so its own label would stay H.265.
  const shownCodecLabel = (nativeVideo && codecFromPipeline(parsecTelemetry?.pipelineLabel)) || activeCodecLabel;
  const parsecFormatString =
    parsecTelemetry?.pipelineLabel ||
    `${shownCodecLabel} ${displayWidth}x${displayHeight}`;

  const { fps: averageFps, health: measuredHealth, events: problems, session } = useStreamHealth(connected && hasFirstFrame && !covered, {
    captureFps,
    framesReceived: videoFramesReceived,
    framesLost: droppedFrames,
    lossPct: packetLossPct ?? 0,
    pingMs,
    jitterMs,
    encodeMs: displayEncodeMs,
    relayed: pathLabel === "RELAY",
    webFps: nativeVideo ? null : playback?.fps ?? null,
  });
  const health = measuredHealth ?? CHECKING;
  const steadyNow = measuredHealth?.level === "good" && displayBitrateMbps >= 1 ? Math.round(displayBitrateMbps) : null;
  useEffect(() => {
    if (!connected) setSteadyMbps(0);
    else if (steadyNow !== null) setSteadyMbps((best) => Math.max(best, steadyNow));
  }, [connected, steadyNow]);
  // When nothing arrives the measured bitrate is near zero, so base the suggestion on what worked earlier.
  const currentCapMbps = Math.min(bitrateLimit, steadyMbps || displayBitrateMbps || bitrateLimit);
  const calmerMbps = Math.max(3, Math.round(currentCapMbps * 0.6));
  const displayFps = averageFps ?? (nativeVideo ? nativeFps : playback?.fps);
  const ms = (value: number | null, digits = 1) => (value !== null ? `${value.toFixed(digits)} ms` : "—");
  const row = (label: string, value: ReactNode, title?: string) => (
    <div title={title}><dt>{label}</dt><dd>{value}</dd></div>
  );

  const closeOverlay = () => setOverlayVisible(false);

  function toggleController() {
    cancelFocus();
    if (keyboardOpen) changeKeyboard(false);
    setGaming(!gaming);
    closeOverlay();
  }

  function openControllerEditor() {
    cancelFocus();
    if (keyboardOpen) changeKeyboard(false);
    if (document.pointerLockElement === canvasRef.current) document.exitPointerLock?.();
    closeOverlay();
    setGaming(true);
    setEditingController(true);
  }

  /** Runs and shows the picture again. */
  const thenClose = (run: () => void) => () => { run(); closeOverlay(); };
  const touchControls: Action[] = [
    { label: "Keyboard", short: "Keyboard", icon: <Keyboard size={20} />, pressed: keyboardOpen, disabled: !desktopTouchEnabled, run: thenClose(() => {
      cancelFocus();
      changeKeyboard(!keyboardOpen);
    }) },
    { label: "Shortcut keys (Alt+Tab, Esc, F1–F12)", short: "Shortcut keys", icon: <Command size={19} />, pressed: shortcutKeysOpen, disabled: !desktopTouchEnabled, run: thenClose(() => {
      if (shortcutKeysOpen) holdModifiers([]);
      setShortcutKeysOpen(!shortcutKeysOpen);
    }) },
    { label: "Tap where you point, instead of moving the mouse like on a trackpad", short: "Direct touch", icon: <MousePointer2 size={20} />, pressed: mouseMode === "direct" && !gaming, run: () => {
      if (gaming) toggleController();
      else thenClose(() => setMouseMode(mouseMode === "trackpad" ? "direct" : "trackpad"))();
    } },
    { label: "Relative mouse for games", short: "Game mouse", icon: <Crosshair size={20} />, pressed: androidClient ? relativeMouse || pointerLocked : pointerLocked, run: () => {
      // A mouse plugged into the phone is captured like on a PC.
      if (!androidClient || pointerLocked || matchMedia("(any-pointer: fine)").matches) {
        void handleTogglePointerLock();
        return;
      }
      if (gaming) toggleController();
      setMouseMode("trackpad");
      setRelativeMouse(!relativeMouse);
      closeOverlay();
    } },
    ...touchControllerAvailable ? [
      { label: "Touch controller", short: "Controller", icon: <Gamepad2 size={21} />, pressed: gaming, disabled: settingsOpen, run: toggleController },
      { label: "Edit controller layout", short: "Edit controller", icon: <SlidersHorizontal size={19} />, disabled: settingsOpen, run: openControllerEditor },
    ] : [],
    ...hostScreens && screensOpen ? [{ label: "Show the host's next screen", short: "Next screen", icon: <Monitor size={19} />, run: () => void chooseScreen(nextScreen(hostScreens)) }] : [],
  ];

  const openPanel = (tab: PanelTab) => {
    setPanelTab(tab);
    setOverlayVisible(true);
  };
  const streamMenu = (): MenuEntry[] => [
    { label: "Refresh the picture", icon: <RefreshCw size={16} />, disabled: !connected, run: () => void invoke("request_keyframe", { reason: "asked by the viewer", lastGoodFrameId: null }).then(() => onNotice("Asked the host for a fresh picture."), () => {}) },
    { label: "Stream volume", icon: <Volume2 size={16} />, slider: { value: volume, max: 200, change: onVolume } },
    ...voice.room ? [{ label: voice.me.muted ? "Unmute" : "Mute", icon: voice.me.muted ? <MicOff size={16} /> : <Mic size={16} />, keys: "Ctrl+Shift+F9", run: () => voice.setMe({ ...voice.me, muted: !voice.me.muted }) }] : [],
    ...voice.room || social.me !== null ? [{ label: "Chat and voice", icon: <MessageCircle size={16} />, checked: socialOpen, run: () => setSocialOpen(!socialOpen) }] : [],
    "line",
    ...actions.map(({ short, icon, pressed, disabled, run }) => ({ label: short, icon, checked: pressed, disabled, run })),
    "line",
    ...hostScreens && screensOpen ? [{ label: "Screen", icon: <Monitor size={16} />, items: [
      ...hostScreens.displays.map((screen) => ({ label: screenLabel(hostScreens.displays, screen), checked: hostScreens.current === screen.id, run: () => void chooseScreen(screen.id) })),
      ...hostScreens.can_combine ? [{ label: "All screens", checked: isAllScreens(hostScreens), run: () => void chooseScreen(ALL_SCREENS) }] : [],
    ] }] : [],
    { label: "Quality", icon: <Gauge size={16} />, items: [
      { label: "Frame rate", items: FPS_PICKS.map((fps) => ({ label: fps ? `${fps} FPS` : "Max", checked: fpsLimit === fps, run: () => { keepForGame({ fps }); setFpsLimit(fps); } })) },
      { label: "Bitrate cap", items: BITRATE_PICKS.map((mbps) => ({ label: mbps >= MAX_STREAM_BITRATE_MBPS ? "Host’s limit" : `${mbps} Mbps`, checked: bitrateLimit === mbps, run: () => void chooseBitrate(mbps) })) },
    ] },
    { label: "Advanced", icon: <SlidersHorizontal size={16} />, items: [
      ...panelTabs.map((tab) => ({ label: tab.label, run: () => openPanel(tab.id) })),
      "line",
      { label: "Lock mouse", checked: pointerLocked, disabled: noControl, run: () => void handleTogglePointerLock() },
      ...shortcutCaptureClient ? [{ label: "Send system shortcuts to host", checked: keyboardCapture, disabled: noControl, run: () => void toggleKeyboardCapture() }] : [],
      { label: "Stall recovery", checked: recoverStalls, run: () => setRecoverStalls(!recoverStalls) },
      { label: "Reconnect controller", disabled: gamepadPort === null, run: () => void invoke("reconnect_stream_gamepad").catch((error) => onNotice(String(error))) },
    ] },
    ...watching ? [{ label: controlAsked ? "Asked the host" : "Request control", icon: <MousePointerClick size={16} />, disabled: controlAsked, run: () => void askControl() }] : [],
    "line",
    { label: "Shortcut keys", icon: <Keyboard size={16} />, run: onShortcuts },
    { label: "Settings", icon: <Settings size={16} />, run: onOpenSettings },
    { label: "Disconnect", icon: <LogOut size={16} />, danger: true, run: onDisconnect },
  ];
  const handleContextMenu = (event: ReactMouseEvent<HTMLDivElement>) => {
    // Something inside has its own use for the right button.
    if (event.defaultPrevented) return;
    const onPicture = event.target === canvasRef.current;
    // A long touch is a right click for the host.
    if (onPicture && ((event.nativeEvent as PointerEvent).pointerType === "touch" || !(noControl || held || !connected || (event.ctrlKey && event.shiftKey)))) {
      event.preventDefault();
      return;
    }
    if (document.pointerLockElement) document.exitPointerLock();
    openMenu(event, streamMenu());
  };

  // Over several monitors, the controls stay on the main one.
  const main = spanning && monitors.length > 1 ? monitors[0] : null;
  const mainMonitor = main ? {
    "--main-left": `${main[0] / window.devicePixelRatio}px`,
    "--main-top": `${main[1] / window.devicePixelRatio}px`,
    "--main-right": `${(Math.max(...monitors.map((monitor) => monitor[2])) - main[2]) / window.devicePixelRatio}px`,
    "--main-bottom": `${(Math.max(...monitors.map((monitor) => monitor[3])) - main[3]) / window.devicePixelRatio}px`,
  } as CSSProperties : undefined;
  const turned = turn === 0 ? undefined : turn === 2 ? { transform: "rotate(180deg)" } : {
    position: "absolute", inset: "50% auto auto 50%", width: "100cqh", height: "100cqw", maxWidth: "none", maxHeight: "none",
    transform: `translate(-50%, -50%) rotate(${turn * 90}deg)`,
  } as const;

  return (
    <div style={mainMonitor} onContextMenu={handleContextMenu} className="vmax-stream relative w-full min-w-0 min-h-0 flex-1 overflow-hidden bg-black flex flex-col select-none">
      <div className="relative flex-1 min-w-0 min-h-0 [container-type:size]">
        <canvas
          id="stream-canvas"
          ref={canvasRef}
          tabIndex={-1}
          data-picture-fit={pictureFit}
          data-turn={turn}
          style={turned}
          onPointerMove={handleCanvasPointerMove}
          onPointerDown={handleCanvasPointerDown}
          onMouseDown={handleMouseDown}
          onAuxClick={(event) => event.preventDefault()}
          onPointerUp={handleCanvasPointerUp}
          onPointerCancel={(event) => {
            if (pen.take(event)) return;
            if (event.pointerType === "touch") desktopTouch.end(event, true);
            else releaseMouse();
          }}
          onPointerLeave={(event) => void pen.take(event)}
          onLostPointerCapture={(event) => {
            if (event.pointerType === "touch") desktopTouch.end(event, true);
          }}
          onWheel={handleCanvasWheel}
          aria-label="Remote stream video canvas"
          className={`w-full h-full max-w-full max-h-full ${pictureFit === "stretch" ? "object-fill" : "object-contain"} block touch-none outline-none ${nativeVideo ? "opacity-0" : ""} ${hideCursor ? "cursor-none" : "cursor-default"}`}
        />

        <canvas ref={fallbackCanvasRef} hidden aria-hidden="true" style={turned}
          className={`pointer-events-none absolute inset-0 h-full w-full ${pictureFit === "stretch" ? "object-fill" : "object-contain"} ${nativeVideo ? "opacity-0" : ""}`} />
        {desktopTouchEnabled && hardwareCursor && (
          <div
            ref={touchCursorRef}
            hidden
            aria-hidden="true"
            className="pointer-events-none absolute top-0 left-0"
          >
            <MousePointer2 className="-translate-x-1 -translate-y-0.5 h-4 w-4 fill-white stroke-zinc-950 drop-shadow-md" />
          </div>
        )}
        {!hasFirstFrame && (
          <div className="pointer-events-none absolute inset-0 flex flex-col items-center justify-center gap-3">
            <div role="status" className="rounded-xl border border-zinc-800/80 bg-zinc-950/85 px-4 py-2 font-mono text-xs text-zinc-400">
              {connected ? streamNotice : pairingPin ? "Waiting for the host. Both screens must show the same number:" : "Connecting…"}
            </div>
            {!connected && pairingPin && <output aria-label="Your number" className="vmax-pin" style={{ color: "#fff" }}>{pairingPin}</output>}
            {!connected && (
              <button type="button" data-stream-controls className="vmax-secondary pointer-events-auto" onClick={onDisconnect}>Cancel</button>
            )}
            {connected && noPicture && <>
              <p className="max-w-xs text-center text-xs text-zinc-400">Connected, but the host’s picture hasn’t arrived. Its screen may be asleep or still starting.</p>
              <div data-stream-controls className="vmax-chip-row pointer-events-auto">
                <button type="button" className="vmax-primary" onClick={() => void invoke("request_keyframe", { reason: "no picture yet", lastGoodFrameId: null }).catch(() => {})}>Ask again</button>
                <button type="button" className="vmax-secondary" onClick={onDisconnect}>Disconnect</button>
              </div>
            </>}
          </div>
        )}
      </div>

      {connected && drawing && !covered && <>
        <DrawLayer map={pointOnStream} onError={drawingFailed} />
        <button type="button" data-stream-controls className="vmax-secondary absolute bottom-4 left-1/2 z-30 -translate-x-1/2"
          onClick={() => setDrawing(false)}><Pencil size={15} /> Stop drawing</button>
      </>}

      {touchAvailable && (
        <textarea
          ref={keyboardRef}
          aria-label="Remote keyboard"
          tabIndex={-1}
          autoCapitalize="off"
          autoComplete="off"
          autoCorrect="off"
          spellCheck={false}
          className="pointer-events-none absolute left-1/2 top-1/2 h-4 w-4 resize-none p-0 text-base opacity-0"
          onInput={handleKeyboardInput}
          onCompositionStart={() => {
            composing.current = true;
          }}
          onCompositionEnd={(event) => {
            composing.current = false;
            if (document.activeElement === event.currentTarget) flushText(event.currentTarget);
          }}
          onBlur={() => {
            composing.current = false;
            setKeyboardOpen(false);
          }}
          onKeyDown={(event) => {
            if (event.key === "Escape") {
              event.preventDefault();
              changeKeyboard(false);
            }
          }}
        />
      )}

      {desktopTouchEnabled && touchFirst && (shortcutKeysOpen || keyboardOpen || heldModifiers.length > 0) && (
        <ShortcutKeys
          held={heldModifiers}
          onHold={(code) => holdModifiers(heldModifiers.includes(code) ? heldModifiers.filter((held) => held !== code) : [...heldModifiers, code])}
          onKeys={pressKeys}
          onClose={() => {
            holdModifiers([]);
            setShortcutKeysOpen(false);
            if (keyboardOpen) changeKeyboard(false);
          }}
        />
      )}

      {connected && !covered && control?.controller !== false && touchControllerAvailable && gaming && (
        <TouchGamepad
          layout={controllerLayout}
          opacity={controllerOpacity}
          size={controllerSize}
        />
      )}

      {mouseButtonsVisible && (
        <div
          role="group"
          // One hole per button, so the gap between them shows the game.
          data-native-video-group
          aria-label="Mouse buttons"
          className="absolute right-4 bottom-4 z-20 flex gap-2 pr-[env(safe-area-inset-right)] pb-[env(safe-area-inset-bottom)]"
        >
          {([[0, "Left"], [2, "Right"]] as const).map(([button, label]) => {
            const release = () => {
              if (pressedMouse.current.delete(button))
                void dispatchRemoteInput({ kind: "mouse_button", button, pressed: false });
            };
            return (
              <button
                key={button}
                type="button"
                aria-label={`${label} mouse button`}
                className="h-14 w-20 touch-none rounded-xl border border-white/30 bg-black/50 text-xs font-medium text-white active:bg-sky-700/70"
                onPointerDown={(event) => {
                  event.preventDefault();
                  event.currentTarget.setPointerCapture(event.pointerId);
                  if (pressedMouse.current.has(button)) return;
                  pressedMouse.current.add(button);
                  void dispatchRemoteInput({ kind: "mouse_button", button, pressed: true });
                }}
                onPointerUp={release}
                onPointerCancel={release}
                onLostPointerCapture={release}
                onContextMenu={(event) => event.preventDefault()}
              >
                {label}
              </button>
            );
          })}
        </div>
      )}

      {connected && editingController && !settingsOpen && (
        <ControllerEditor
          initial={controllerLayout}
          opacity={controllerOpacity}
          size={controllerSize}
          onSave={saveControllerLayout}
          onClose={() => setEditingController(false)}
        />
      )}

      {connected && !editingController && (overlayVisible || !gameOverlay.hidden) && (
        <div
          data-stream-controls
          // One hole per child: the bar is wider than the panel, and a shared hole blacked out the video beside it.
          data-native-video-group
          onPointerDown={(event) => {
            if (
              document.activeElement === keyboardRef.current &&
              event.target instanceof Element &&
              event.target.closest("button")
            )
              event.preventDefault();
          }}
          className="pointer-events-none absolute top-[calc(var(--main-top)+4px)] left-[calc(var(--main-left)+12px)] z-40 grid w-max grid-cols-[minmax(0,max-content)_auto_minmax(0,1fr)] *:pointer-events-auto max-w-[calc(100vw-1.5rem)] items-start justify-items-start gap-2 pt-[env(safe-area-inset-top)]"
        >
          <button
            type="button"
            aria-expanded={overlayVisible}
            aria-controls="stream-overlay-panel"
            aria-label={overlayVisible ? "Hide stream controls" : "Show stream controls"}
            onClick={() => setOverlayVisible(!overlayVisible)}
            className="stream-handle"
            data-compact={gaming || !showTelemetryPill}
          >
            {!gaming && showTelemetryPill && (
              <>
                <span className="stream-health" data-level={health.level} role="img" aria-label={`Stream: ${health.label}`} title={health.text} />
                {health.level !== "good" && <span className="stream-cause" data-level={health.level}>{health.label}</span>}
                <StatsStrip stats={{
                  codec: shownCodecLabel, path: pathLabel, pathWhy, fps: displayFps ?? null, encodeMs: displayEncodeMs,
                  rttMs: pingMs > 0 ? pingMs : null, decodeMs: displayDecodeMs, lossPct: packetLossPct ?? null, mbps: displayBitrateMbps,
                }} />
              </>
            )}
            {(gaming || !showTelemetryPill) && <>
              <VmaXLogo size={22} className="stream-logo" />
              {/* With the stats hidden, still show that something is wrong. */}
              {health.level !== "good" && (
                <span className="stream-health" data-level={health.level} role="img" aria-label={`Stream: ${health.label}`} title={health.text} />
              )}
            </>}
            <ChevronDown size={20} className={overlayVisible ? "rotate-180" : ""} />
          </button>
          {(social.me !== null || voice.room) && (overlayVisible || socialOpen || social.unread > 0 || social.voice.joined || voice.room) && (
            <button type="button" className="stream-handle" aria-pressed={socialOpen} data-compact
              aria-label={social.unread > 0 ? `Chat, ${social.unread} new` : "Chat and voice"} title="Chat and voice"
              onClick={() => setSocialOpen(!socialOpen)}>
              <MessageCircle size={18} />
              {social.unread > 0 && <span className="vmax-nav-badge">{social.unread}</span>}
            </button>
          )}
          {control && (watching || overlayVisible) && (
            <span className="stream-control" data-watching={watching} role="status">
              {watching ? <><Eye size={15} aria-hidden="true" /><span>View only</span></>
                : <><MousePointerClick size={15} aria-hidden="true" /><span>{control.keyboard || control.mouse ? "Control enabled" : "Controller only"}</span></>}
              {watching && <button type="button" className="vmax-secondary stream-small-button" disabled={controlAsked} onClick={() => void askControl()}>{controlAsked ? "Asked the host" : "Request control"}</button>}
            </span>
          )}

          <div
            id="stream-overlay-panel"
            aria-label="Stream controls"
            className={overlayVisible ? "stream-panel col-span-3" : "hidden"}
          >
            <div className="stream-panel-tabs">
              <div className="vmax-switch" role="group" aria-label="Panel">
                {panelTabs.map((tab) => (
                  <button key={tab.id} type="button" aria-pressed={panelTab === tab.id} onClick={() => setPanelTab(tab.id)}>{tab.label}</button>
                ))}
              </div>
            </div>
            <div className="stream-panel-body">
            {panelTab === "performance" && <>
            <section className="stream-panel-section">
              <div className="flex items-start gap-2.5">
                <span className="stream-health mt-1.5" data-level={health.level} aria-hidden="true" />
                <div className="min-w-0 flex-1">
                  <p className="text-sm text-zinc-100">{health.text}</p>
                  {health.fix && <p className="mt-1 text-xs text-zinc-400">{health.fix}</p>}
                  {health.network && health.level === "poor" && calmerMbps < currentCapMbps && (
                    <button type="button" className="vmax-secondary mt-2" onClick={() => void chooseBitrate(calmerMbps)}>
                      Lower bitrate to {calmerMbps} Mbps
                    </button>
                  )}
                </div>
              </div>
              {/* The bar above already shows most of these unless it is hidden or compact. */}
              {(gaming || !showTelemetryPill) && (
                <dl className="stream-tiles">
                  {row("FPS", displayFps ?? "—", "Frames drawn per second")}
                  {row("Ping", pingMs > 0 ? ms(pingMs, 0) : "—", "Time to the host and back")}
                  {row("Delay", ms(displayPipelineMs, 0), delayTitle)}
                  {row("Loss", packetLossPct !== undefined ? `${packetLossPct.toFixed(1)}%` : "—", "Packets lost on the way, including the ones Desklasso repaired")}
                </dl>
              )}
              <dl className="stream-details">
                {row("Picture", parsecFormatString)}
                {!gaming && showTelemetryPill && row("Delay", ms(displayPipelineMs, 0), delayTitle)}
                {row("Connection", pathLabel, pathWhy)}
                {qos && row("Packet priority", qos)}
                {row("Bitrate", `${displayBitrateMbps.toFixed(1)} Mbps`)}
                {row("Ping variation", pingMs > 0 ? ms(jitterMs) : "—")}
                {row("Frame pacing", playback && playback.intervalMs > 0 ? `${playback.intervalMs.toFixed(1)} ± ${playback.jitterMs.toFixed(1)} ms` : "—",
                  "Median interval between presented frames and the 95th-percentile deviation from it")}
                {!touchFirst && row("Game mouse", mouseLockKind === "raw" ? "Raw, no acceleration" : mouseLockKind === "system" ? "System cursor" : "Not locked",
                  "Raw reads the mouse itself, so the pointer speed and acceleration settings on this computer don't change how far the game turns")}
              </dl>
              {overlayVisible && (voice.room || social.voice.joined) && <VoiceNumbers nameOf={(id) => {
                const person = voice.room?.people.find((person) => person.id === id);
                return person ? roomName(person) : personName(social.people, id);
              }} />}
              {pathLabel === "RELAY" && <p className="text-xs text-[var(--vmax-warm)]">
                Relayed. For a steadier stream, turn on UPnP on the host’s router.
              </p>}
            </section>

            <section className="stream-panel-section">
              <details className="vmax-disclosure">
                <summary>Recent problems ({problems.length}) <ChevronDown size={15} /></summary>
                {problems.length === 0 ? <p className="vmax-status pb-2">None in this session.</p> : (
                  <ul className="stream-problems">{problems.map((problem) => (
                    <li key={problem.at.getTime()}>
                      <time dateTime={problem.at.toISOString()}>{problem.at.toLocaleTimeString()}</time>
                      <span><strong>{problem.label}</strong>, {problem.seconds} s<small>{problem.text}</small></span>
                    </li>
                  ))}</ul>
                )}
              </details>
              <details className="vmax-disclosure">
                <summary>All measurements <ChevronDown size={15} /></summary>
                <dl className="stream-details pb-2">
                  {row("Capture (host)", ms(displayCaptureMs, 2), "Reading the screen and waiting for the encoder. Only newer Windows hosts tell.")}
                  {row("Encode (host)", ms(displayEncodeMs, 2))}
                  {row("Network, one way", ms(displayNetworkMs, 2), "Estimated from the ping")}
                  {row("Smoothing", ms(displaySmoothingMs, 2), "Pictures wait this long so that an uneven network doesn't show")}
                  {row("Decode", ms(displayDecodeMs, 2))}
                  {row("Drawing", ms(displayRenderMs, 2))}
                  {row("All together", ms(displayPipelineMs, 1), delayTitle)}
                  {row("Host capture FPS", connected ? captureFps ?? "—" : "—")}
                  {row(nativeVideo ? "Native output FPS" : "Decode FPS", nativeVideo ? nativeFps : playback?.decodeFps ?? "—")}
                  {row("Receive drops / s", connected ? dropsPerSecond : "—")}
                  {row("Viewer drops / s", connected && decoderDropsPerSecond !== null
                    ? decoderDropsPerSecond + (nativeVideo ? 0 : playback?.discardedFps ?? 0) : "—")}
                  {row("Whole pictures asked for, last minute", connected ? keyframesPerMinute : "—")}
                  {row("Repaired packets (FEC)", connected ? fecRecoveredShards : "—")}
                  {(connectionPath === "lan_raw_udp" || connectionPath === "direct_raw_udp") && <>
                    {row("UDP ring drops", udpReceiveRingDrops)}
                    {row("Missing UDP data packets", udpMissingDataPackets)}
                  </>}
                </dl>
              </details>
              <DiagnosticsButtons build={streamDiagnostics} />
            </section>
            </>}

            {panelTab === "stream" && <>
            {!touchFirst && <section className="stream-panel-section">{tiles(actions)}</section>}
            <section className="stream-panel-section">
              {hostScreens && hostScreens.displays.length > 0 && (
                <>
                  <div className="stream-setting">
                    <span id="stream-screen-label">Host screen</span>
                    {!touchFirst && screensOpen && <span className="text-zinc-400"><kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>D</kbd> next</span>}
                  </div>
                  <div className="stream-chips stream-screen-chips" role="group" aria-labelledby="stream-screen-label">
                    <button type="button" aria-pressed={hostScreens.current === null} disabled={!screensOpen}
                      onClick={() => void chooseScreen(null)}>Automatic</button>
                    {hostScreens.displays.map((screen) => (
                      <button key={screen.id} type="button" aria-pressed={hostScreens.current === screen.id}
                        disabled={!screensOpen} onClick={() => void chooseScreen(screen.id)}>
                        {screenLabel(hostScreens.displays, screen)}
                      </button>
                    ))}
                    {hostScreens.can_combine && (
                      <button type="button" aria-pressed={isAllScreens(hostScreens) && !perMonitor} disabled={!screensOpen}
                        onClick={() => void chooseScreen(ALL_SCREENS)}>All screens in one picture</button>
                    )}
                    {hostScreens.can_combine && onSpan && windowsClient && (
                      <button type="button" aria-pressed={isAllScreens(hostScreens) && perMonitor} disabled={!screensOpen || !nativeVideo}
                        aria-describedby={nativeVideo ? undefined : "stream-span-problem"}
                        title="Their main screen on your main monitor, the next one on your next monitor"
                        onClick={() => void chooseScreen(ALL_SCREENS, true)}>One on each monitor <small>Experimental</small></button>
                    )}
                  </div>
                  {hostScreens.can_combine && onSpan && windowsClient && !nativeVideo && (
                    <p id="stream-span-problem" className="text-xs text-zinc-400">One on each monitor needs the graphics card to play the stream directly, and it isn’t right now.{nativeProblem && ` Reason: ${nativeProblem}.`}</p>
                  )}
                  {!hostScreens.can_switch && hostScreens.displays.length > 1 && (
                    <p role="status" className="text-xs text-zinc-400">{screenAsked ? "Asked the host. Waiting for an answer."
                      : hostScreens.can_ask ? "The host is asked first." : "The host hasn’t allowed you to change screens."}</p>
                  )}
                  {screenFeedback && <p role="alert" className="text-xs text-[var(--vmax-danger)]">{screenFeedback}</p>}
                </>
              )}
              <label className="stream-setting">
                Picture
                <select value={pictureFit} onChange={(event) => {
                  const fit = event.target.value === "stretch" ? "stretch" : "fit";
                  localStorage.setItem("vmax.picture-fit", fit);
                  setPictureFit(fit);
                }}>
                  <option value="fit">Keep host shape</option>
                  <option value="stretch">Stretch to fill</option>
                </select>
              </label>
              {fullscreen === false && onToggleFullscreen && pictureFit === "fit" && (
                <button type="button" className="vmax-secondary stream-small-button w-full" onClick={() => {
                  setWindowSizeError(false);
                  if (canvasRef.current) void matchWindowToPicture(canvasRef.current).catch(() => setWindowSizeError(true));
                }}>Match window to host</button>
              )}
              {windowSizeError && <p role="alert" className="text-xs text-[var(--vmax-danger)]">Could not resize the window.</p>}
            </section>
            <section className="stream-panel-section">
              <div className="stream-setting">
                <span id="stream-fps-label">Frame rate</span>
                <span className="text-zinc-400">{fpsLimit ? `At most ${fpsLimit} FPS` : "As fast as this screen"}</span>
              </div>
              <div className="stream-chips" role="group" aria-labelledby="stream-fps-label">
                {FPS_PICKS.map((fps) => (
                  <button key={fps} type="button" aria-pressed={fpsLimit === fps} onClick={() => {
                    keepForGame({ fps });
                    setFpsLimit(fps);
                  }}>{fps || "Max"}</button>
                ))}
              </div>
              <div className="stream-setting">
                <span id="stream-bitrate-label">Bitrate cap</span>
                <span className="text-zinc-400">{bitrateLimit >= MAX_STREAM_BITRATE_MBPS ? "Host’s limit" : `${bitrateLimit} Mbps`}</span>
              </div>
              <div className="stream-chips" role="group" aria-labelledby="stream-bitrate-label">
                {BITRATE_PICKS.map((mbps) => (
                  <button key={mbps} type="button" aria-pressed={bitrateLimit === mbps} onClick={() => void chooseBitrate(mbps)}>
                    {mbps >= MAX_STREAM_BITRATE_MBPS ? "Max" : mbps}
                  </button>
                ))}
              </div>
              <form className="stream-setting" onSubmit={(event) => {
                event.preventDefault();
                const mbps = Math.round(Number(new FormData(event.currentTarget).get("mbps")));
                if (mbps >= 1) void chooseBitrate(Math.min(mbps, MAX_STREAM_BITRATE_MBPS));
              }}>
                <label htmlFor="stream-bitrate-custom">Other</label>
                <span className="flex items-center gap-1.5">
                  <input id="stream-bitrate-custom" name="mbps" className="stream-number" type="number" inputMode="numeric"
                    min={1} max={MAX_STREAM_BITRATE_MBPS} placeholder="Mbps" required />
                  <button type="submit" className="vmax-secondary stream-small-button">Set</button>
                </span>
              </form>
              {bitrateFeedback && <p role="status" className="text-xs text-zinc-400">{bitrateFeedback}</p>}
            </section>
            <section className="stream-panel-section">
              <label className="stream-setting">
                Settings for
                <select value={game ?? ""} onChange={(event) => chooseGame(event.target.value || null)}>
                  <option value="">Every game</option>
                  {Object.keys(profiles).sort().map((name) => <option key={name} value={name} translate="no">{name}</option>)}
                </select>
              </label>
              {game ? (
                <div className="stream-setting">
                  <span className="text-xs text-zinc-400">Changes to the bitrate, frame rate and touch controller stay with this game.</span>
                  <button type="button" className="vmax-secondary stream-small-button" onClick={() => forgetGame(game)}>Forget</button>
                </div>
              ) : (
                <form className="stream-setting" key={social.playing} onSubmit={(event) => {
                  event.preventDefault();
                  const name = String(new FormData(event.currentTarget).get("game")).trim();
                  if (!name) return;
                  beforeGame.current = { mbps: bitrateLimit, fps: fpsLimit };
                  keepForGame({}, name);
                  setGame(name);
                }}>
                  <label htmlFor="stream-game-name">Game</label>
                  <span className="flex min-w-0 items-center gap-1.5">
                    <input id="stream-game-name" name="game" className="stream-number stream-game-name" maxLength={80} required placeholder="Name" defaultValue={social.playing ?? ""} />
                    <button type="submit" className="vmax-secondary stream-small-button">Add</button>
                  </span>
                </form>
              )}
            </section>
            </>}

            {panelTab === "controls" && noControl && (
              <section className="stream-panel-section"><p className="vmax-status">{watching ? "You can only watch until the host gives you control." : "The host lets you use a controller, not the keyboard and mouse."}</p></section>
            )}
            {panelTab === "controls" && !watching && touchFirst && (
              <section className="stream-panel-section">{tiles([...touchControls, ...actions])}</section>
            )}

            {panelTab === "controls" && !watching && !touchFirst && (
              <section className="stream-panel-section">
              <div className="stream-setting">
                <span>Controller port {gamepadPort ?? "—"}</span>
                <button
                  type="button"
                  className="vmax-secondary stream-small-button"
                  disabled={gamepadPort === null}
                  onClick={() => {
                    setGamepadError(null);
                    void invoke("reconnect_stream_gamepad").catch((error) => setGamepadError(String(error)));
                  }}
                  title="Reconnect controller"
                >
                  Reconnect
                </button>
              </div>
              {gamepadError && <p role="alert" className="text-xs text-[var(--vmax-danger)]">{gamepadError}</p>}
                {touchControllerAvailable && (
                  <div className="grid grid-cols-2 gap-2">
                    <button type="button" aria-pressed={gaming} className={touchButton} onClick={toggleController}>
                      <Gamepad2 className="h-4 w-4" /> {gaming ? "Hide touch controller" : "Touch controller"}
                    </button>
                    <button type="button" className={touchButton} onClick={openControllerEditor}>
                      <SlidersHorizontal className="h-4 w-4" /> Edit controller
                    </button>
                  </div>
                )}
                <button
                  type="button"
                  disabled={inputBlocked}
                  onClick={handleTogglePointerLock}
                  title="Lock the mouse to the stream for games that turn the camera with it"
                  aria-label="Toggle FPS mouse lock"
                  aria-pressed={pointerLocked}
                  className={touchButton}
                >
                  <Crosshair className="h-4 w-4" />
                  <span>{pointerLocked ? "Unlock mouse" : "Lock mouse"}</span>
                </button>

                {!androidClient && (
                  <>
                    <label className="stream-setting">
                      Locked mouse speed
                      <select value={mouseSpeed} onChange={(event) => {
                        localStorage.setItem("vmax.mouse-speed", event.target.value);
                        setMouseSpeed(Number(event.target.value));
                      }}>
                        {MOUSE_SPEEDS.map((speed) => <option key={speed} value={speed}>{speed}%</option>)}
                      </select>
                    </label>
                    <button
                      type="button"
                      aria-pressed={reverseScroll}
                      onClick={() => {
                        localStorage.setItem("vmax.reverse-scroll", reverseScroll ? "0" : "1");
                        setReverseScroll(!reverseScroll);
                      }}
                      className={touchButton}
                    >
                      <ArrowDownUp className="h-4 w-4" />
                      <span>Reverse scrolling: {reverseScroll ? "on" : "off"}</span>
                    </button>
                  </>
                )}

                <button
                  type="button"
                  aria-pressed={recoverStalls}
                  onClick={() => setRecoverStalls((enabled) => !enabled)}
                  className={touchButton}
                >
                  <Gauge className="h-4 w-4" />
                  <span>Stall recovery: {recoverStalls ? "on" : "off"}</span>
                </button>

                {shortcutCaptureClient && (
                  <div className="grid gap-2">
                    <button
                      type="button"
                      aria-pressed={keyboardCapture}
                      disabled={inputBlocked}
                      className={touchButton}
                      onClick={() => void toggleKeyboardCapture()}
                    >
                      <Keyboard className="h-4 w-4" />
                      {keyboardCapture ? "Release keyboard" : "Send system shortcuts to host"}
                    </button>
                    <label className="stream-setting">
                      Release shortcut
                      <select
                        aria-label="Keyboard capture release shortcut"
                        disabled={keyboardCapture}
                        value={releaseKey}
                        onChange={(event) => {
                          const key = event.target.value as ReleaseKey;
                          localStorage.setItem("vmax.keyboard-release-key", key);
                          setReleaseKey(key);
                        }}
                      >
                        {(Object.keys(RELEASE_KEYS) as ReleaseKey[]).map((key) => (
                          <option value={key} key={key}>
                            Ctrl + Alt + {RELEASE_KEYS[key]}
                          </option>
                        ))}
                      </select>
                    </label>
                    <p className="text-xs text-zinc-400">Esc twice gives you the keyboard and mouse back.</p>
                    {captureError && (
                      <div role="alert" className="text-xs text-[var(--vmax-danger)]">
                        {captureError}
                      </div>
                    )}
                  </div>
                )}
              </section>
            )}
            </div>
            <div className="stream-panel-foot">
              <button type="button" className="vmax-icon-button" aria-label="Open settings" title="Settings" onClick={onOpenSettings}><Settings size={16} /></button>
              <button type="button" className="vmax-icon-button" aria-haspopup="menu" aria-label="More options" title="More options" onClick={(event) => openMenu(event, streamMenu())}><Ellipsis size={16} /></button>
              <button type="button" className="vmax-secondary vmax-danger-button" data-danger aria-label="Disconnect" onClick={onDisconnect}><LogOut size={15} /> Disconnect</button>
            </div>
          </div>
          {(pointerLockError || windowModeError) && (
            <p role="status" className="col-span-3 rounded-lg bg-black px-3 py-2 text-xs text-white">
              {pointerLockError || windowModeError}
            </p>
          )}
        </div>
      )}
      {connected && !editingController && socialOpen && (social.me !== null || voice.room) && (
        <div data-stream-controls className="stream-social">
          <SocialPanel social={social} overlay={gameOverlay} tools={tools} room={voice} onClose={() => setSocialOpen(false)} />
        </div>
      )}
    </div>
  );
}

import { useCallback, useEffect, useMemo, useRef, useState, type MouseEvent as ReactMouseEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getVersion } from "@tauri-apps/api/app";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  ArrowRight,
  AudioLines,
  Bell,
  ChevronDown,
  Copy,
  Globe,
  Hash,
  HeadphoneOff,
  Headphones,
  Image,
  Keyboard,
  Link2,
  Megaphone,
  Monitor,
  MonitorPlay,
  Mic,
  MicOff,
  MonitorUp,
  Palette,
  PanelRight,
  PhoneCall,
  PhoneOff,
  Plus,
  ScanLine,
  Radio,
  RefreshCw,
  ScreenShareOff,
  Search,
  Settings,
  Share2,
  Shield,
  Square,
  SlidersHorizontal,
  Volume2,
  Wifi,
  Users,
  X,
} from "lucide-react";
import "./App.css";
import { AdminPrompts } from "./components/AdminPrompts";
import { ExtraDisplay, type DisplayDriver } from "./components/ExtraDisplay";
import { HostingDashboard } from "./components/HostingDashboard";
import { HostSetup } from "./components/HostSetup";
import { ConnectionCheck } from "./components/ConnectionCheck";
import { CopyReportButton, appReport } from "./components/DiagnosticsButtons";
import { AccountPanel } from "./components/AccountPanel";
import { INSTALL_NOTE, UpdateButton, UpdatePanel, type AppUpdate } from "./components/UpdatePanel";
import { SettingsModal, type SettingsTab } from "./components/SettingsModal";
import { SavedConnectionsPanel } from "./components/SavedConnectionsPanel";
import { QrScanner } from "./components/QrScanner";
import { StreamViewer } from "./components/StreamViewer";
import { TitleBar } from "./components/TitleBar";
import { FirstRun } from "./components/FirstRun";
import { AppearanceStudio, LookPicker } from "./components/AppearanceStudio";
import { FriendsPage } from "./components/FriendsPage";
import { AdminConsole } from "./components/AdminConsole";
import { StreamPreview } from "./components/StreamPreview";
import { VoicePage } from "./components/VoicePage";
import { VoiceBar, VoiceSettings, useVoiceStats } from "./components/VoiceParts";
import { ContextMenu, openMenu, type MenuEntry } from "./components/ContextMenu";
import { MiniBar, useMiniPlayer } from "./components/MiniPlayer";
import { QuickSwitcher } from "./components/QuickSwitcher";
import { RoomDrawer, type GuestRole } from "./components/RoomDrawer";
import { ShortcutsDialog } from "./components/ShortcutsDialog";
import { SideBar } from "./components/SideBar";
import { StreamCard } from "./components/StreamCard";
import { codecFromPipeline } from "./lib/diagnostics";
import { useSharePreview } from "./lib/streamPreview";
import type { Place } from "./lib/switcher";
import type { OverlayKey } from "./lib/overlayKeys";
import { measureRefreshHz, recommendPreset, type EncoderGpu, type Recommendation } from "./config/recommend";
import { loadLocalAvatar, saveLocalAvatar } from "./lib/avatar";
import { installWindowsPicker } from "./lib/pickFile";
import type { Edges } from "./lib/picture";
import {
  BASE_THEMES,
  applyAppearance,
  loadAppearance,
  loadWallpaper,
  paletteFromPixels,
  samplePixels,
  saveAppearance,
  saveWallpaper,
  type Appearance,
} from "./lib/appearance";
import { DEFAULT_FRIEND_PERMISSIONS, declineKnock, friendLimits, grantKnock, inviteFriend, type Friend, type Knock, type MyComputer } from "./lib/friends";
import { updateProfileAvatar } from "./lib/friends";
import { useFriends, type SlotPermissions } from "./lib/useFriends";
import { applySoundChoice, loadSoundChoice } from "./lib/soundDevices";
import { qosLabel, useQos } from "./lib/qos";
import { useSocial } from "./lib/useSocial";
import { useGameOverlay } from "./lib/gameOverlay";
import { useStreamTools } from "./lib/useStreamTools";
import { useSaved } from "./lib/saved";
import { ring } from "./lib/callSounds";
import { useVoiceRoom } from "./lib/useVoiceRoom";
import { isRoomLink, roomName, sameRoom, type RoomPerson } from "./lib/voiceRoom";
import { readInvite, webInvite } from "./lib/inviteLink";
import { openUrl } from "@tauri-apps/plugin-opener";
import { MAX_STREAM_BITRATE_MBPS, STREAM_FRAMERATES, parseConfig, useVmaXConfig } from "./config/defaults";
import type {
  AccountDevice,
  DiscoveredHost,
  HardwareTelemetry,
  LocalRelayStatus,
  NetworkTelemetry,
  PacketLogEntry,
  RelayRoom,
  SavedConnections,
  SavedConnectionUpdate,
  SyncStatus,
  VmaXConfig,
} from "./types";
import { connectionPathLabel } from "./types";

const EMPTY_TELEMETRY: NetworkTelemetry = {
  role: null,
  phase: "idle",
  room_code: null,
  invite_uri: null,
  local_udp_addr: null,
  public_reflexive_addr: null,
  active_peer_addr: null,
  relayed: false,
  cert_fingerprint: null,
  rtt_ms: 0,
  min_rtt_ms: 0,
  packet_loss_pct: 0,
  target_bitrate_bps: 0,
  congestion_state: "stable",
  video_frames_tx: 0,
  video_frames_rx: 0,
  video_frames_dropped: 0,
  fec_recovered_shards: 0,
  audio_packets_tx: 0,
  audio_packets_rx: 0,
  input_events_tx: 0,
  input_events_rx: 0,
  last_error: null,
};

const IDLE_HARDWARE: HardwareTelemetry = {
  nvencLoadPct: 0,
  vramUsedGb: 0,
  vramTotalGb: 0,
  cpuLoadPct: 0,
  encodeLatencyMs: 0,
  decodeLatencyMs: 0,
  fps: 0,
};

type AppView = "lobby" | "hosting" | "streaming";

const DEFAULT_SIGNALING_URL = "ws://127.0.0.1:8787";
const SIGNALING_STORAGE_KEY = "vmax.signaling-url";
const EMPTY_SAVED: SavedConnections = { networks: [] };

function savedSignalingUrl(): string {
  try {
    return localStorage.getItem(SIGNALING_STORAGE_KEY) || DEFAULT_SIGNALING_URL;
  } catch {
    return DEFAULT_SIGNALING_URL;
  }
}

/** A hosting device refreshes its entry every 5 minutes; older ones are treated as offline. */
const DEVICE_STALE_SECONDS = 15 * 60;

function deviceReady(device: AccountDevice): boolean {
  return !!device.invite && Date.now() / 1000 - device.updated < DEVICE_STALE_SECONDS;
}

/** Asleep, but its last entry says which network card wakes it. */
function deviceAsleep(device: AccountDevice): boolean {
  return !deviceReady(device) && !!device.invite?.startsWith("vmax://wake") && device.invite.includes("mac=");
}

/** Settings as stored in the account. The TURN login is left out: it syncs encrypted with the Sync PIN. */
function cloudSettingsJson(config: VmaXConfig): string {
  return JSON.stringify({ ...config, network: { ...config.network, turnServer: "", turnUsername: "", turnPassword: "" } });
}

/** What a friend who wants this person to come is asking. */
const COMES = { voice: "calls you to a voice chat", invite: "invites you to their PC" };

function storedFlag(key: string): boolean {
  try { return localStorage.getItem(key) === "1"; } catch { return false; }
}

function storeFlag(key: string, on: boolean) {
  try { localStorage.setItem(key, on ? "1" : "0"); } catch { /* Keeps working for this session. */ }
}

/** Stable random id for this install; names this device in the account's device list. */
function deviceId(): string {
  try {
    const existing = localStorage.getItem("vmax.deviceId");
    if (existing && /^[A-Za-z0-9]{8,40}$/.test(existing)) return existing;
    const bytes = crypto.getRandomValues(new Uint8Array(12));
    const id = Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
    localStorage.setItem("vmax.deviceId", id);
    return id;
  } catch {
    return "unsaveddevice";
  }
}

function hasTauriRuntime(): boolean {
  return (
    typeof window !== "undefined" &&
    ("__TAURI_INTERNALS__" in window || "__TAURI__" in window)
  );
}

type Page = "home" | "friends" | "voice" | "sessions" | "preview" | "appearance" | "admin";

function storedPalette(): string[] | null {
  try {
    const raw: unknown = JSON.parse(localStorage.getItem("vmax.streamPalette") ?? "null");
    return Array.isArray(raw) && raw.length > 0 && raw.every((color) => typeof color === "string" && /^#[0-9a-f]{6}$/i.test(color)) ? raw : null;
  } catch {
    return null;
  }
}

/** A stable empty list, so nothing runs again while there is no voice chat. */
const NOBODY: RoomPerson[] = [];

export function App() {
  const isAndroid = /Android/i.test(navigator.userAgent);
  const canHost = /Windows|Linux x86_64/i.test(navigator.userAgent) && !isAndroid;
  // A Chromebook can show its screen, but only while someone is there to allow it.
  const [chromebook, setChromebook] = useState(false);
  useEffect(() => {
    if (isAndroid && hasTauriRuntime()) void invoke<boolean>("is_chromebook").then(setChromebook).catch(() => {});
  }, [isAndroid]);
  const canShare = canHost || chromebook;
  const defaultMode = canShare ? "host" : "join";
  const canChangeStreamWindow = !isAndroid && hasTauriRuntime();
  const {
    config,
    presets,
    activePresetId,
    applyPreset,
    savePreset,
    deletePreset,
    updateVideo,
    updateAudio,
    updateNetwork,
    updateCustomization,
    resetConfig,
    replaceConfig,
    applyAutomaticConfig,
    applyLongDistanceConfig,
  } = useVmaXConfig();

  // First launch on this PC: no saved settings yet, so the best-fitting preset may be applied once.
  const [firstLaunch] = useState(() => {
    try { return !window.localStorage.getItem("vmax.config.v1") && !window.localStorage.getItem("vmax.recommended.v1"); } catch { return false; }
  });
  const [recommended, setRecommended] = useState<Recommendation | null>(null);
  const uploadMbps = config.video.hostUploadMbps;
  useEffect(() => {
    if (!canHost) return;
    let cancelled = false;
    void (async () => {
      const listed = hasTauriRuntime() ? await invoke<EncoderGpu[] | null>("list_encoder_gpus").catch(() => null) : null;
      const gpus = Array.isArray(listed) ? listed : [];
      const refreshHz = await measureRefreshHz();
      if (cancelled) return;
      setRecommended(recommendPreset({
        gpus,
        cores: navigator.hardwareConcurrency || 0,
        refreshHz,
        screenWidth: Math.round(window.screen.width * (window.devicePixelRatio || 1)),
        uploadMbps,
      }));
    })();
    return () => { cancelled = true; };
  }, [canHost, uploadMbps]);
  useEffect(() => {
    if (!firstLaunch || !recommended || !hasTauriRuntime()) return;
    try {
      if (window.localStorage.getItem("vmax.recommended.v1")) return;
      window.localStorage.setItem("vmax.recommended.v1", recommended.id);
    } catch { return; }
    applyPreset(recommended.id);
  }, [firstLaunch, recommended, applyPreset]);

  const { hapticsEnabled, hapticsIntensity, smoothest } = config.customization;
  useEffect(() => {
    if (hasTauriRuntime()) void invoke("set_smoothest", { enabled: smoothest }).catch(console.error);
  }, [smoothest]);
  useEffect(() => {
    if (hasTauriRuntime()) {
      void invoke("set_haptics_enabled", { enabled: hapticsEnabled, intensity: hapticsIntensity }).catch(console.error);
    }
  }, [hapticsEnabled, hapticsIntensity]);

  const [view, setView] = useState<AppView>("lobby");
  /** The stream plays in the corner, and the rest of Desklasso is there as usual. */
  const [miniWanted, setMini] = useState(false);
  const mini = miniWanted && view === "streaming";
  const miniPlayer = useMiniPlayer();
  /** The usual pages are on screen. */
  const shellShown = view !== "streaming" || mini;
  const [menuOpen, setMenuOpen] = useState(false);
  const [dialog, setDialog] = useState<"switcher" | "shortcuts" | null>(null);
  /** Something of Desklasso has the mouse and keyboard, so the stream does not. */
  const held = mini || menuOpen || dialog !== null;
  const [streamVolume, setStreamVolume] = useState(100);
  const [streamSilent, setStreamSilent] = useState(false);
  useEffect(() => { if (hasTauriRuntime()) void invoke("set_stream_volume", { percent: streamSilent ? 0 : streamVolume }).catch(() => {}); }, [streamVolume, streamSilent]);
  useEffect(() => {
    if (view === "streaming") return;
    setMini(false);
    setStreamSilent(false);
  }, [view]);
  const [voiceTab, setVoiceTab] = useState<"stage" | "chat">("stage");
  const [drawerOpen, setDrawerOpen] = useSaved("vmax.drawer", true);

  // Appearance Studio: CSS variables only, so nothing re-renders the stream.
  const [appearance, setAppearanceState] = useState<Appearance>(loadAppearance);
  const [wallpaper, setWallpaperState] = useState<string | null>(loadWallpaper);
  const [streamPalette, setStreamPalette] = useState<string[] | null>(storedPalette);
  useEffect(() => { applyAppearance(appearance, wallpaper); }, [appearance, wallpaper]);
  function setAppearance(next: Appearance) {
    setAppearanceState(next);
    saveAppearance(next);
  }
  function setWallpaper(dataUrl: string | null): boolean {
    if (!saveWallpaper(dataUrl)) return false;
    setWallpaperState(dataUrl);
    return true;
  }
  const baseColor = BASE_THEMES.find((theme) => theme.id === appearance.base)?.colors.base ?? "#0b0d12";
  // Auto-Grab from the stream: one small read of the picture, never during playback frames.
  function captureStreamPalette() {
    const canvas = document.querySelector<HTMLCanvasElement>("#stream-canvas");
    if (!canvas) return;
    const pixels = samplePixels(canvas, canvas.width, canvas.height);
    const palette = pixels ? paletteFromPixels(pixels, baseColor) : [];
    if (!palette.length) return;
    setStreamPalette(palette);
    try { localStorage.setItem("vmax.streamPalette", JSON.stringify(palette)); } catch { /* Keep it for this run. */ }
  }
  useEffect(() => {
    if (!streamPalette?.length || appearance.accentMode !== "auto" || appearance.sampleFrom !== "stream") return;
    if (appearance.accent === streamPalette[0]) return;
    setAppearance({ ...appearance, accent: streamPalette[0] });
    // Only a new palette moves the accent.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [streamPalette]);
  const [windowPreference, setWindowPreference] = useState(() => ({ fullscreen: storedFlag("vmax.fullscreen") }));
  useEffect(() => { storeFlag("vmax.fullscreen", windowPreference.fullscreen); }, [windowPreference]);
  const [streamFullscreen, setStreamFullscreen] = useState(false);
  const [windowModeError, setWindowModeError] = useState<string | null>(null);
  const windowModeRequest = useRef(Promise.resolve());
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [mode, setMode] = useState<"host" | "join">(defaultMode);
  const [page, setPage] = useState<Page>("home");
  const [queuedLink, setQueuedLink] = useState<string | null>(null);
  const [settingsTab, setSettingsTab] = useState<SettingsTab>("general");
  const theme = config.customization.theme;
  useEffect(() => { document.documentElement.dataset.theme = theme; }, [theme]);
  const [signalingUrl, setSignalingUrl] = useState(savedSignalingUrl);
  const [enableStun, setEnableStun] = useState(true);
  const [relayOnly, setRelayOnly] = useState(false);
  // Never stream through a relay; a viewer that can't connect directly gets an error instead.
  const [directOnly, setDirectOnly] = useState(() => storedFlag("vmax.directOnly"));
  useEffect(() => { storeFlag("vmax.directOnly", directOnly); }, [directOnly]);
  const [relayTesting, setRelayTesting] = useState(false);
  const [relayTestResult, setRelayTestResult] = useState<string | null>(null);
  const [buildVersion, setBuildVersion] = useState<string | null>(null);
  useEffect(() => {
    if (hasTauriRuntime()) void getVersion().then(setBuildVersion).catch(() => {});
  }, []);

  async function testRelay() {
    setRelayTesting(true);
    setRelayTestResult(null);
    try {
      const result = await invoke<{ elapsed_ms: number; media_forwarded: boolean }>("test_media_relay", { endpoint: signalingUrl });
      setRelayTestResult(result.media_forwarded
        ? `Packets forwarded in both directions · ${result.elapsed_ms} ms round trip from this device`
        : `Regional signaling reached in ${result.elapsed_ms} ms`);
    } catch (error) {
      setRelayTestResult(`Relay test failed. ${String(error)}`);
    } finally {
      setRelayTesting(false);
    }
  }
  const [displays, setDisplays] = useState<{ id: string; width: number; height: number; x: number; y: number }[]>([]);
  const [captureDisplay, setCaptureDisplay] = useState(() => localStorage.getItem("vmax.captureDisplay") ?? "");
  const [matchViewerDisplay, setMatchViewerDisplay] = useState(() => storedFlag("vmax.matchViewer"));
  useEffect(() => {
    localStorage.setItem("vmax.captureDisplay", captureDisplay);
    storeFlag("vmax.matchViewer", matchViewerDisplay);
  }, [captureDisplay, matchViewerDisplay]);
  /** Saved, because a PC without a monitor hosts again by itself after a restart. */
  const [virtualDisplay, setVirtualDisplay] = useState(() => localStorage.getItem("vmax.virtualDisplay") === "1");
  const [virtualDriver, setVirtualDriver] = useState<DisplayDriver>("missing");
  const [hostOnlyInput, setHostOnlyInput] = useState(() => storedFlag("vmax.hostOnlyInput"));
  const [guestControllerOnly, setGuestControllerOnly] = useState(() => storedFlag("vmax.guestControllerOnly"));
  // One person at a time on the keyboard and mouse, the host first.
  const [exclusiveInput, setExclusiveInput] = useState(() => !storedFlag("vmax.everyoneControls"));
  /** New guests only watch until the host gives them control. */
  const [guestsWatchFirst, setGuestsWatchFirst] = useState(() => storedFlag("vmax.guestsWatchFirst"));
  /** The host let someone in although only the host had control. Until this session ends, everyone else watches. */
  const [controlGiven, setControlGiven] = useState(false);
  const hostOnlyNow = hostOnlyInput && !controlGiven;
  const watchFirst = guestsWatchFirst || controlGiven;
  /** While someone is connected this PC's screens are black, and it locks when they leave. */
  const [privacy, setPrivacy] = useState(() => ({ hide: storedFlag("vmax.hideScreen"), lock: storedFlag("vmax.lockAfter") }));
  const canHide = hasTauriRuntime() && /Windows/i.test(navigator.userAgent);
  const changePrivacy = useCallback(async (next: typeof privacy) => {
    await invoke("set_privacy", next);
    setPrivacy(next);
    storeFlag("vmax.hideScreen", next.hide);
    storeFlag("vmax.lockAfter", next.lock);
  }, []);
  // Automatic hosting after a restart must keep these limits.
  useEffect(() => {
    storeFlag("vmax.hostOnlyInput", hostOnlyInput);
    storeFlag("vmax.guestControllerOnly", guestControllerOnly);
    storeFlag("vmax.everyoneControls", !exclusiveInput);
    storeFlag("vmax.guestsWatchFirst", guestsWatchFirst);
  }, [hostOnlyInput, guestControllerOnly, exclusiveInput, guestsWatchFirst]);
  useEffect(() => {
    if (!hasTauriRuntime()) return;
    const taken = listen("vmax://input-taken-back", () => { setHostOnlyInput(true); setControlGiven(false); });
    return () => void taken.then((stop) => stop());
  }, []);
  const [viewerRequest, setViewerRequest] = useState<{ pin: string | null } | null>(null);
  const [pairingPin, setPairingPin] = useState<string | null>(null);
  /** Guests waiting for a yes to change the shown screen, and guests that have it. */
  const [screenRequests, setScreenRequests] = useState<number[]>([]);
  const [screenSlots, setScreenSlots] = useState<Record<number, boolean>>({});
  async function allowScreens(slot: number, allowed: boolean) {
    await invoke("set_guest_screens", { slot, allowed });
    setScreenRequests((waiting) => waiting.filter((other) => other !== slot));
    setScreenSlots((now) => ({ ...now, [slot]: allowed }));
  }
  const [displayError, setDisplayError] = useState("");

  const findVirtualDriver = useCallback(async () => {
    setVirtualDriver(await invoke<DisplayDriver>("virtual_display").catch(() => "missing" as const));
  }, []);
  // At once, because hosting can start by itself before anyone opens the Host page.
  useEffect(() => { if (hasTauriRuntime()) void findVirtualDriver(); }, [findVirtualDriver]);

  async function refreshDisplays() {
    if (!hasTauriRuntime()) return;
    try {
      setDisplays(await invoke<typeof displays>("list_host_displays"));
      await findVirtualDriver();
      setDisplayError("");
    } catch (err) {
      setDisplayError(String(err));
    }
  }
  useEffect(() => {
    if (mode === "host" && view === "lobby") void refreshDisplays();
  }, [mode, view]);
  const [inviteInput, setInviteInput] = useState("");
  const [qrOpen, setQrOpen] = useState(false);
  const [telemetry, setTelemetry] = useState<NetworkTelemetry>(EMPTY_TELEMETRY);
  const telemetryRevision = useRef(0);
  const [hardware, setHardware] = useState<HardwareTelemetry>(IDLE_HARDWARE);
  const [relayStatus, setRelayStatus] = useState<LocalRelayStatus>({
    running: false,
    ws_url: null,
    lan_ws_url: null,
  });
  const [pingHistory, setPingHistory] = useState<number[]>([]);
  const [logs, setLogs] = useState<PacketLogEntry[]>([]);
  const [playerNotices, setPlayerNotices] = useState<{ id: number; text: string; expires: number }[]>([]);
  const nextNotice = useRef(0);
  const notify = useCallback((text: string) => {
    const notice = { id: nextNotice.current++, text, expires: Date.now() + 4_000 };
    setPlayerNotices((previous) => [...previous.slice(-7), notice]);
  }, []);
  useEffect(() => {
    if (hasTauriRuntime()) void applySoundChoice(loadSoundChoice()).catch(() => {});
  }, []);
  const qosStatus = useQos(config.network.qosEnabled, config.network.qosAutoFallback);
  const qos = qosLabel(qosStatus);
  const qosWarning = qosStatus?.warning === true;
  const [qosWarningSeen, setQosWarningSeen] = useState(false);
  useEffect(() => { if (!qosWarning) setQosWarningSeen(false); }, [qosWarning]);
  const [uiError, setUiError] = useState<string | null>(null);
  // Kept for a report made after the message is gone.
  useEffect(() => { if (uiError) void invoke("note_page_problem", { text: uiError }).catch(() => undefined); }, [uiError]);
  // Before hosting can start by itself.
  useEffect(() => {
    if (canHide && (privacy.hide || privacy.lock)) void changePrivacy(privacy).catch((error) => setUiError(String(error)));
    // Only what was saved; later changes are sent when they are made.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  useEffect(() => installWindowsPicker(setUiError), []);
  const [busy, setBusy] = useState(false);
  const [saved, setSaved] = useState<SavedConnections>(EMPTY_SAVED);
  const [account, setAccount] = useState<SyncStatus | null>(null);
  const [showFirstRun, setShowFirstRun] = useState(false);
  const [alwaysAvailable, setAlwaysAvailable] = useState(() => storedFlag("vmax.alwaysAvailable"));
  // Always available: this PC's wake link, published instead of an invite while it isn't hosting.
  const [wakeLink, setWakeLink] = useState<string | null>(null);
  const [wakingDevice, setWakingDevice] = useState<string | null>(null);
  const [accountDevices, setAccountDevices] = useState<AccountDevice[]>([]);
  const [accountDevicesError, setAccountDevicesError] = useState<string | null>(null);
  const thisDevice = useRef(deviceId());
  // Set while a session runs that a wake request started: it ends when the guest leaves.
  const wakeSession = useRef<{ sawGuest: boolean; hosting?: boolean; timer?: number } | null>(null);
  const [lastJoin, setLastJoin] = useState<{ code: string; endpoint: string } | null>(null);
  const pendingJoin = useRef<typeof lastJoin>(null);
  // Rejoins made after a streaming client session broke; null when not armed.
  const [dropRetries, setDropRetries] = useState<number | null>(null);
  const clientPhase = useRef<string>("idle");
  const rejoinInFlight = useRef(false);
  const [joinTab, setJoinTab] = useState<"invite" | "discover">("invite");
  const [discoveredHosts, setDiscoveredHosts] = useState<DiscoveredHost[]>([]);
  const [relayRooms, setRelayRooms] = useState<RelayRoom[]>([]);
  const [relayListNote, setRelayListNote] = useState<string | null>(null);
  const [scanError, setScanError] = useState<string | null>(null);
  const [scanning, setScanning] = useState(false);
  const stopping = useRef(false);

  const isConnected = telemetry.phase === "connected";
  /** How many monitors the stream wants to cover, and where they are once it does. */
  const [spanWanted, setSpanWanted] = useState(0);
  const [monitors, setMonitors] = useState<Edges[]>([]);
  const span = canChangeStreamWindow && view === "streaming" && !mini && isConnected ? spanWanted : 0;
  const spanned = useRef(false);
  const wantsFullscreen = canChangeStreamWindow && view === "streaming" && !mini && isConnected && windowPreference.fullscreen && span === 0;

  useEffect(() => {
    if (isAndroid && hasTauriRuntime()) {
      void invoke("set_stream_immersive", { active: view === "streaming" && isConnected }).catch(() => {});
    }
  }, [isAndroid, view, isConnected]);

  // During Android playback MediaCodec renders into a SurfaceView composited
  // below the WebView. The page must stay transparent or the opaque lobby /
  // streaming backgrounds would cover the native picture.
  useEffect(() => {
    if (!isAndroid || !hasTauriRuntime()) return;
    const root = document.documentElement;
    root.classList.toggle("vmax-native-video", view === "streaming");
    return () => root.classList.remove("vmax-native-video");
  }, [isAndroid, view]);

  // Glass blur costs GPU time. While a stream plays here, or this PC encodes for a guest,
  // every backdrop filter is switched off so the frames come first.
  const streamingNow = view === "streaming" || (view === "hosting" && isConnected);
  useEffect(() => {
    const root = document.documentElement;
    root.classList.toggle("vmax-streaming", streamingNow);
    return () => root.classList.remove("vmax-streaming");
  }, [streamingNow]);
  useEffect(() => {
    if (view !== "streaming" || !isConnected) return;
    const timer = window.setTimeout(captureStreamPalette, 20_000);
    return () => window.clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [view, isConnected]);

  useEffect(() => {
    if (!canChangeStreamWindow) return;
    let superseded = false;
    windowModeRequest.current = windowModeRequest.current.then(async () => {
      if (superseded) return;
      try {
        const appWindow = getCurrentWindow();
        if (span === 0 && spanned.current) {
          spanned.current = false;
          setMonitors([]);
          await invoke("span_monitors", { count: 0 });
        }
        if (await appWindow.isFullscreen() !== wantsFullscreen) {
          await appWindow.setFullscreen(wantsFullscreen);
        }
        if (span > 0) {
          const covered = await invoke<Edges[]>("span_monitors", { count: span });
          spanned.current = covered.length > 1;
          setMonitors(covered);
          if (!spanned.current) notify("This needs a second monitor on this PC. Showing all screens in one picture.");
        }
        if (!superseded) {
          setStreamFullscreen(wantsFullscreen);
          setWindowModeError(null);
        }
      } catch {
        if (!superseded) setWindowModeError("Could not change the window mode. Try again.");
      }
    });
    return () => { superseded = true; };
  }, [canChangeStreamWindow, wantsFullscreen, windowPreference, span]);

  const isSessionActive =
    telemetry.phase !== "idle" &&
    telemetry.phase !== "disconnected" &&
    telemetry.phase !== "failed";
  useEffect(() => { if (!isSessionActive) setControlGiven(false); }, [isSessionActive]);

  // A host that only waits for viewers (Always available keeps one waiting all day) still
  // looks for updates; a viewer watching or joining does not.
  const isStreaming = isSessionActive && !(telemetry.role === "host" && telemetry.phase === "waiting_for_peer");

  // Looks for a new version at start and every 6 hours, but never while streaming.
  const [update, setUpdate] = useState<AppUpdate | null>(null);
  const [updateDismissed, setUpdateDismissed] = useState(false);
  const [updateChecking, setUpdateChecking] = useState(false);
  const [updateCheckedAt, setUpdateCheckedAt] = useState<Date | null>(null);
  const [updateError, setUpdateError] = useState<string | null>(null);
  const [autoUpdate, setAutoUpdate] = useState(() => !storedFlag("vmax.autoUpdateOff"));
  const lastUpdateCheck = useRef(-Infinity);
  async function checkForUpdate(automatic = false) {
    setUpdateChecking(true);
    setUpdateError(null);
    try {
      setUpdate(await invoke<AppUpdate | null>("check_for_update"));
      lastUpdateCheck.current = performance.now();
      setUpdateCheckedAt(new Date());
      setUpdateDismissed(false);
    } catch (error) {
      // Offline or a session started: the next automatic round tries again. Settings still
      // shows why, so a check that keeps failing (on a phone, say) can be reported.
      const message = String(error);
      if (!automatic || !message.includes("session started")) setUpdateError(message);
    } finally {
      setUpdateChecking(false);
    }
  }
  const [updateInstalling, setUpdateInstalling] = useState(false);
  async function installUpdate() {
    setUpdateInstalling(true);
    setUpdateError(null);
    try {
      setUpdate(await invoke<AppUpdate>("install_update"));
    } catch (error) {
      // The panel shows the reason and links to the download page.
      setUpdateError(String(error));
      openSettings("general");
    } finally {
      setUpdateInstalling(false);
    }
  }
  const restartToUpdate = () => void invoke("restart_to_update").catch((error) => setUiError(String(error)));
  useEffect(() => {
    if (!hasTauriRuntime() || import.meta.env.DEV || isStreaming || !autoUpdate) return;
    const check = () => {
      if (performance.now() - lastUpdateCheck.current >= 6 * 60 * 60_000) void checkForUpdate(true);
    };
    const first = window.setTimeout(check, 10_000);
    const timer = window.setInterval(check, 30 * 60_000);
    return () => { window.clearTimeout(first); window.clearInterval(timer); };
  }, [isStreaming, autoUpdate]);

  useEffect(() => {
    if (hasTauriRuntime()) {
      void invoke<SavedConnections>("get_saved_connections").then(setSaved).catch((error) => setUiError(String(error)));
    }
  }, []);

  useEffect(() => {
    if (!hasTauriRuntime()) {
      return;
    }

    const unlistenPresence = listen<{ slot: number; joined: boolean }>("vmax://player-presence", ({ payload }) => {
      if (payload.joined) guestCame.current(payload.slot);
      notify(`Player ${payload.slot + 1} ${payload.joined ? "joined" : "left"}`);
      if (!payload.joined && payload.slot === 0) setViewerRequest(null);
      setScreenRequests((waiting) => waiting.filter((slot) => slot !== payload.slot));
      setScreenSlots((now) => ({ ...now, [payload.slot]: false }));
    });
    const unlistenScreens = listen<number>("vmax://screen-request", ({ payload }) =>
      setScreenRequests((waiting) => waiting.includes(payload) ? waiting : [...waiting, payload]));
    const unlistenJoin = listen<unknown>("vmax://join-request", ({ payload }) => setViewerRequest({ pin: typeof payload === "string" ? payload : null }));
    const unlistenPin = listen<string>("vmax://pairing-pin", ({ payload }) => setPairingPin(payload));

    const unlistenTel = listen<NetworkTelemetry>("vmax://telemetry", (event) => {
      if (stopping.current) return;
      telemetryRevision.current += 1;
      setTelemetry(event.payload);
      if (event.payload.role === "client") {
        // Only a stream that was up and then broke is rejoined; a clean host stop arrives as "disconnected".
        if (event.payload.phase === "failed" && clientPhase.current === "connected") setDropRetries(0);
        else if (event.payload.phase === "connected") setDropRetries(null);
        clientPhase.current = event.payload.phase;
      }
      if (event.payload.phase === "connected") {
        if (event.payload.role === "client" && pendingJoin.current) setLastJoin(pendingJoin.current);
        setPingHistory((prev) => [...prev.slice(-23), event.payload.rtt_ms]);
      } else if (
        event.payload.phase === "idle" ||
        event.payload.phase === "disconnected"
      ) {
        setPingHistory([]);
      }
      if (event.payload.last_error && event.payload.phase === "failed") {
        setUiError(event.payload.last_error);
      }
      if (
        event.payload.role === "client" &&
        (event.payload.phase === "disconnected" || event.payload.phase === "failed")
      ) {
        setHardware(IDLE_HARDWARE);
        setView("lobby");
        void invoke("stop_session").catch(() => {});
      }
    });
    const revision = telemetryRevision.current;
    void unlistenTel.then(() => invoke<NetworkTelemetry>("get_network_snapshot"))
      .then((snapshot) => {
        if (revision !== telemetryRevision.current) return;
        // The page was reloaded in the middle of a session. Hosting goes on; a stream has to be joined again.
        if (snapshot.role === "client" && snapshot.phase !== "idle") {
          void invoke("stop_session").catch(() => {});
          return;
        }
        setTelemetry(snapshot);
        if (snapshot.role === "host" && !["idle", "disconnected", "failed"].includes(snapshot.phase)) setView("hosting");
      })
      .catch(() => {});

    const unlistenHw = listen<HardwareTelemetry>(
      "vmax://hardware-telemetry",
      (event) => {
        setHardware(event.payload);
      },
    );

    const unlistenLog = listen<PacketLogEntry>("vmax://packet-log", (event) => {
      setLogs((prev) => [event.payload, ...prev].slice(0, 40));
      if (event.payload.direction === "FALLBACK") notify(event.payload.summary);
    });

    const unlistenRelay = listen<LocalRelayStatus>("vmax://relay-status", (event) => {
      setRelayStatus(event.payload);
      if (event.payload.running && event.payload.ws_url) {
        setSignalingUrl((cur) =>
          cur.includes("127.0.0.1") || cur.includes("localhost")
            ? (event.payload.ws_url ?? cur)
            : cur,
        );
      }
    });

    return () => {
      unlistenPresence.then((f) => f()).catch(() => {});
      unlistenJoin.then((f) => f()).catch(() => {});
      unlistenPin.then((f) => f()).catch(() => {});
      unlistenScreens.then((f) => f()).catch(() => {});
      unlistenTel.then((f) => f()).catch(() => {});
      unlistenHw.then((f) => f()).catch(() => {});
      unlistenLog.then((f) => f()).catch(() => {});
      unlistenRelay.then((f) => f()).catch(() => {});
    };
  }, []);

  const nextNoticeExpiry = playerNotices[0]?.expires;
  useEffect(() => {
    if (nextNoticeExpiry === undefined) return;
    const timer = window.setTimeout(() => {
      const now = Date.now();
      setPlayerNotices((previous) => previous.filter(({ expires }) => expires > now));
    }, Math.max(0, nextNoticeExpiry - Date.now()));
    return () => window.clearTimeout(timer);
  }, [nextNoticeExpiry]);

  const livePingMs = isConnected ? telemetry.rtt_ms : 0;

  const sparklineSamples =
    pingHistory.length >= 2
      ? pingHistory
      : pingHistory.length === 1
        ? [pingHistory[0], pingHistory[0]]
        : [0, 0];

  const useRelayOnly = mode === "host" && relayOnly;

  async function handleToggleRelay() {
    setUiError(null);
    if (!hasTauriRuntime()) {
      setUiError("The local relay only runs in the Desklasso desktop app.");
      return;
    }
    try {
      const next = await invoke<LocalRelayStatus>("toggle_local_signaling", {
        enable: !relayStatus.running,
      });
      setRelayStatus(next);
      if (next.running && next.ws_url) {
        setSignalingUrl(next.ws_url);
      }
    } catch (err) {
      setUiError(String(err));
    }
  }

  function buildStartSessionParams(endpoint = signalingUrl) {
    return {
      signaling_url: endpoint.trim() || DEFAULT_SIGNALING_URL,
      enable_stun: enableStun,
      turn_server: config.network.turnServer ?? "",
      turn_username: config.network.turnUsername ?? "",
      turn_password: config.network.turnPassword ?? "",
      max_bitrate_mbps: config.video.bitrateMbps,
      host_upload_mbps: config.video.hostUploadMbps,
      strict_quality: config.video.strictQuality,
      protocol: config.network.protocol,
      resolution: config.video.resolution,
      framerate: config.video.framerate,
      frame_pacing: config.video.framePacing,
      sharpness: config.video.sharpness,
      upscaling: config.video.upscaling,
      lock_resolution: config.video.lockResolution,
      constant_fps: config.video.constantFps,
      unlimited_bitrate: config.video.unlimitedBitrate,
      nvenc: config.video.nvenc,
      jitter_window_ms: config.network.packetWindowMs,
      encoder: config.video.encoder,
      encoder_gpu: config.video.encoderGpu,
      codec: config.video.codec,
      chroma: config.video.chroma,
      ai_noise_suppression: config.audio.aiNoiseSuppression,
      stream_computer_audio: config.audio.streamComputerAudio,
      audio_output_id: config.audio.outputDeviceId || null,
      capture_display: captureDisplay || null,
      match_viewer_display: !!captureDisplay && matchViewerDisplay,
      virtual_display: (virtualDriver === "on" || virtualDriver === "off") && virtualDisplay,
      host_only_input: hostOnlyInput,
      exclusive_input: exclusiveInput,
      direct_only: directOnly,
      guest_controller_only: guestControllerOnly,
      guests_watch_first: guestsWatchFirst,
      audio_process_id: config.audio.gameOnly ? Number(config.audio.gamePid) : null,
      exclude_discord_audio: config.audio.excludeDiscord,
      exclude_apps: config.audio.gameOnly ? [] : config.audio.excludeApps.split(",").map((app) => app.trim()).filter(Boolean),
      audio_bitrate_kbps: config.audio.bitrateKbps,
      fec_redundancy_pct: config.network.fecRedundancyPct,
      hardware_cursor: config.network.hardwareCursor,
      custom_relay_url: config.network.customRelayUrl.trim(),
      pause_cloudflare_at_limit: config.network.pauseCloudflareAtLimit,
    };
  }


  async function handleStartHost(automatic = false) {
    setUiError(null);
    if (config.audio.streamComputerAudio && config.audio.gameOnly && !config.audio.excludeDiscord
      && (!/^[1-9]\d{0,9}$/.test(config.audio.gamePid) || Number(config.audio.gamePid) > 0xffffffff)) {
      setUiError("Enter your game's process ID in Settings → Network & Audio, or turn off computer audio.");
      return;
    }
    if (!hasTauriRuntime()) {
      setUiError("Hosting only works in the Desklasso desktop app.");
      return;
    }

    setDropRetries(null);
    setBusy(true);
    const revision = ++telemetryRevision.current;
    try {
      let endpoint: string | undefined;
      const auto = config.network.protocol === "auto";
      if (!auto) {
        endpoint = await invoke<string>("prepare_internet", {
          preferredRelay: /^wss:\/\//i.test(signalingUrl.trim()) ? signalingUrl.trim() : null,
          additionalRelays: saved.networks.map((network) => network.endpoint),
        }).catch(() => DEFAULT_SIGNALING_URL);
      }
      const params = buildStartSessionParams(endpoint);
      if (params.capture_display) {
        const screens = await invoke<typeof displays>("list_host_displays").catch(() => null);
        if (screens && !screens.some((screen) => screen.id === params.capture_display)) {
          params.capture_display = null;
          params.match_viewer_display = false;
          notify("The monitor you chose isn’t connected. Sharing the main one.");
        }
      }
      const snap = await invoke<NetworkTelemetry>("start_host_session", {
        params: {
          ...params,
          relay_only: relayOnly && (auto || /^wss:\/\//i.test(params.signaling_url)),
          direct_only: directOnly && !relayOnly,
          unattended: automatic,
        },
      });
      if (revision === telemetryRevision.current) {
        setTelemetry(snap);
      }
      setView("hosting");
    } catch (err) {
      setUiError(String(err));
      setView("lobby");
    } finally {
      setBusy(false);
    }
  }

  async function handleJoin(override?: { code?: string; endpoint?: string }) {
    setUiError(null);
    setPairingPin(null);
    // A friend join shows my friend name to the host; every other join uses the usual name.
    const asFriend = friendJoin.current;
    friendJoin.current = false;
    if (!asFriend && hasTauriRuntime()) await invoke("set_viewer_label", { label: null }).catch(() => {});
    const trimmed = readInvite(override?.code ?? inviteInput);
    if (!trimmed) {
      setUiError("Paste an invite link or a code to join.");
      return;
    }
    if (isRoomLink(trimmed)) {
      setPage("voice");
      await voice.join(trimmed);
      return;
    }
    if (trimmed.startsWith("vmax://join/cloud/")) {
      setUiError("This is an old account link. Ask the host for their Desklasso invite link or QR code.");
      return;
    }
    if (!hasTauriRuntime()) {
      setUiError("Joining only works in the Desklasso desktop app.");
      return;
    }

    if (!rejoinInFlight.current) setDropRetries(null);
    setBusy(true);
    setView("streaming");
    const revision = ++telemetryRevision.current;
    try {
      const paramsEndpoint = override?.endpoint ?? signalingUrl;
      pendingJoin.current = { code: trimmed, endpoint: paramsEndpoint };
      const snap = await invoke<NetworkTelemetry>("join_session", {
        inviteInput: trimmed,
        params: buildStartSessionParams(paramsEndpoint),
      });
      if (revision === telemetryRevision.current) {
        setTelemetry(snap);
        if (snap.phase === "connected" && pendingJoin.current) setLastJoin(pendingJoin.current);
        if (snap.phase === "failed" || snap.phase === "disconnected") {
          setView("lobby");
          void invoke("stop_session").catch(() => {});
        }
      }
    } catch (err) {
      setUiError(String(err));
      setView("lobby");
    } finally {
      setBusy(false);
    }
  }

  useEffect(() => {
    if (!hasTauriRuntime()) return;
    let current = true;
    const load = () => void invoke<string | null>("take_deep_link")
      .then((link) => { if (current && link) setQueuedLink(link); }).catch(() => {});
    const unlisten = listen("vmax://deep-link-ready", load);
    load();
    return () => { current = false; void unlisten.then((stop) => stop()).catch(() => {}); };
  }, []);

  /** A voice chat that a link outside Desklasso leads to. It opens the microphone, so it asks first. */
  const [voiceAsk, setVoiceAsk] = useState<string | null>(null);
  useEffect(() => {
    if (queuedLink && isRoomLink(readInvite(queuedLink))) {
      setQueuedLink(null);
      setVoiceAsk(readInvite(queuedLink));
      return;
    }
    if (!queuedLink || busy || isSessionActive) return;
    const link = queuedLink;
    setQueuedLink(null);
    setPage("home");
    setMode("join");
    setJoinTab("invite");
    setInviteInput(link);
    void handleJoin({ code: link });
  }, [queuedLink, busy, isSessionActive]);

  function rejoinLastStream() {
    if (!lastJoin || busy || isSessionActive) return;
    setPage("home");
    setMode("join");
    setJoinTab("invite");
    setInviteInput(lastJoin.code);
    void handleJoin(lastJoin);
  }

  async function handleStop() {
    if (stopping.current) return;
    stopping.current = true;
    if (view === "streaming" && isConnected) captureStreamPalette();
    setDropRetries(null);
    pendingJoin.current = null;
    telemetryRevision.current += 1;
    setBusy(true);
    setUiError(null);
    setView("lobby");
    try {
      if (hasTauriRuntime()) {
        await invoke("stop_session").catch(() => {});
      }
      setTelemetry(EMPTY_TELEMETRY);
      setHardware(IDLE_HARDWARE);
      setPingHistory([]);
    } finally {
      stopping.current = false;
      setBusy(false);
    }
  }

  function chooseSignalingUrl(endpoint: string) {
    setSignalingUrl(endpoint);
    try {
      localStorage.setItem(SIGNALING_STORAGE_KEY, endpoint.trim());
    } catch {
      // This session can still use the selected endpoint.
    }
  }

  /** Scans the local network for hosting peers and lists rooms on the selected relay. */
  async function runDiscoveryScan() {
    if (!hasTauriRuntime() || scanning || isSessionActive || busy) return;
    setScanning(true);
    setScanError(null);
    try {
      const endpoint = signalingUrl.trim() || DEFAULT_SIGNALING_URL;
      const [lan, relay] = await Promise.allSettled([
        invoke<DiscoveredHost[]>("scan_lan_hosts"),
        invoke<RelayRoom[]>("list_relay_rooms", { endpoint }),
      ]);
      if (lan.status === "fulfilled") {
        setDiscoveredHosts(lan.value);
      } else {
        setScanError(String(lan.reason));
      }
      if (relay.status === "fulfilled") {
        setRelayRooms(relay.value);
        setRelayListNote(null);
      } else {
        setRelayRooms([]);
        setRelayListNote(`${endpoint} is not answering room listings.`);
      }
    } finally {
      setScanning(false);
    }
  }

  async function refreshAccount() {
    if (!hasTauriRuntime()) return;
    try {
      const status = await invoke<SyncStatus>("sync_status");
      setAccount(status);
      return status;
    } catch {
      setAccount(null);
    }
  }

  // First launch: offer Google sign-in, or skip. Shown once.
  useEffect(() => {
    void refreshAccount().then((status) => {
      if (status?.configured && !status.signed_in && !storedFlag("vmax.firstRunDone")) setShowFirstRun(true);
    });
  }, []);
  const signedIn = !!account?.signed_in;
  const otherDevices = accountDevices.filter((device) => device.id !== thisDevice.current);
  const guestCame = useRef<(slot: number) => void>(() => {});
  const guestNow = useRef<(slot: number) => string>(String);
  const hostInvite = telemetry.role === "host" ? telemetry.invite_uri : null;

  // Friends (Parsec-style): this PC as friends see it, their computers, and knocks.
  const friendJoin = useRef(false);
  const thisComputerName = accountDevices.find((device) => device.id === thisDevice.current)?.name
    ?? (/Windows/i.test(navigator.userAgent) ? "Windows PC" : "Linux PC");
  const hostingNow = telemetry.role === "host" && isSessionActive;
  /** Hosting was started, and its first report takes a few seconds. */
  const hostStarting = view === "hosting" && telemetry.phase === "idle";
  const activePlayers = telemetry.active_players ?? telemetry.guests?.length ?? 0;
  const myComputer = useMemo<MyComputer | null>(() => canHost ? {
    id: thisDevice.current,
    name: thisComputerName,
    platform: /Windows/i.test(navigator.userAgent) ? "windows" : "linux",
    hosting: hostingNow,
    players: hostingNow ? activePlayers : 0,
  } : null, [canHost, thisComputerName, hostingNow, activePlayers]);
  const [sharedVoice, setSharedVoice] = useState<string | null>(null);
  const friendsState = useFriends({
    signedIn,
    email: account?.email ?? null,
    canHost,
    computer: myComputer,
    visible: (page === "friends" || page === "voice") && (view === "lobby" || mini),
    guests: telemetry.role === "host" ? telemetry.guests : undefined,
    voice: sharedVoice,
  });
  const [localAvatar, setLocalAvatar] = useState<string | null>(() => loadLocalAvatar());
  // The account's picture wins, also when it was removed on another device.
  const myAvatar = friendsState.profile?.avatar === undefined ? localAvatar : friendsState.profile.avatar;
  /** Files dropped on the window go to the voice chat, not to the stream. */
  const [dropsToRoom, setDropsToRoom] = useState(false);
  const social = useSocial(telemetry.phase === "connected", notify, friendsState.profile?.name ?? null, myAvatar, undefined, !dropsToRoom);
  // The host drops the controller of a guest that only watches; this saves sending it.
  const inputPaused = settingsOpen || held || (telemetry.role === "client" && social.control?.controller === false);
  useEffect(() => {
    if (hasTauriRuntime()) void invoke("set_stream_input_paused", { paused: inputPaused }).catch(() => {});
  }, [inputPaused]);
  // The voice chat that needs no stream. It goes on when a stream starts or ends.
  const [guestName, setGuestName] = useSaved("vmax.voiceName", "");
  const [voiceOpen, setVoiceOpen] = useSaved("vmax.voiceOpen", true);
  /** Hosting alone shows the voice chat nothing: this person has to share their screen with it. */
  const [sharedInVoice, setSharedInVoice] = useState(false);
  const voiceName = friendsState.profile?.name ?? (guestName.trim() || null);
  const voice = useVoiceRoom({
    name: voiceName,
    avatar: social.myAvatar,
    streaming: sharedInVoice && hostingNow && !!hostInvite?.startsWith("vmax://join/auto?"),
    onNotice: notify,
    beforeJoin: async () => { if (social.voice.joined) await social.setVoice({ joined: false, muted: false, deafened: false }); },
    onWatch: (link) => void watchStream(link),
  });
  const roomChat = useSocial(!!voice.room, notify, voiceName, social.myAvatar, voice.room?.people ?? NOBODY, dropsToRoom);
  const roomDrops = !!voice.room && (telemetry.phase !== "connected" || (page === "voice" && shellShown));
  useEffect(() => setDropsToRoom(roomDrops), [roomDrops]);
  const voiceStats = useVoiceStats(!!voice.room && shellShown);
  useSharePreview(!!voice.room && voice.options.previews && !isAndroid && sharedInVoice && hostingNow, {
    fps: Math.max(0, Math.round(hardware.fps)),
    viewers: activePlayers,
    access: hostOnlyNow || watchFirst ? "viewer" : guestControllerOnly ? "gamepad" : "controller",
  });
  async function watchStream(link: string) {
    if (isSessionActive || busy) {
      setUiError("Leave the current stream before you watch another.");
      return;
    }
    if (voiceName) await invoke("set_viewer_label", { label: voiceName }).catch(() => {});
    friendJoin.current = !!voiceName;
    await handleJoin({ code: link });
  }
  // Ends with the stream or the voice chat, so the next stream is private again.
  useEffect(() => { if (sharedInVoice && (!voice.room || (!hostingNow && !busy && !hostStarting))) setSharedInVoice(false); }, [sharedInVoice, voice.room, hostingNow, busy, hostStarting]);
  function shareInVoice() {
    if (hostingNow ? !hostInvite?.startsWith("vmax://join/auto?") : config.network.protocol !== "auto") {
      setUiError("Sharing in a voice chat needs the Auto connection. You can change it in Settings.");
      return;
    }
    setSharedInVoice(true);
    if (!hostingNow) void handleStartHost();
  }
  // Only a voice chat this person opened: the others' chats are not theirs to show.
  const voiceForFriends = voice.mine && voiceOpen ? voice.room?.link ?? null : null;
  useEffect(() => setSharedVoice(voiceForFriends), [voiceForFriends]);
  const calls = friendsState.knocks.filter((request) => request.kind === "invite" || (request.kind === "voice" && !sameRoom(request.link, voice.room?.link)));
  // Starting to host takes longer than the next look at the knocks, which still finds an answered one.
  const answeredKnocks = useRef(new Set<string>());
  const knockId = (request: Knock) => `${request.friendUid} ${request.at}`;
  const knocks = canHost ? friendsState.knocks.filter((request) => (request.kind === "connect" || request.kind === "host") && !answeredKnocks.current.has(knockId(request))) : [];
  function answerCall(request: Knock, join: boolean) {
    friendsState.setKnocks((previous) => previous.filter((item) => item.friendUid !== request.friendUid));
    if (friendsState.profile) void declineKnock(friendsState.profile, request.friendUid).catch(() => {});
    if (!join || !request.link) return;
    if (request.kind === "invite") {
      void connectToFriend(request.link);
      return;
    }
    setPage("voice");
    void voice.join(request.link);
  }
  /** Gives one guest control, or lets it only watch. The host side enforces it. */
  async function giveControl(slot: number, allow: boolean) {
    const now = await invoke<{ host_only: boolean; slots: SlotPermissions[] }>("set_guest_control", { slot, allow });
    if (hostOnlyNow && !now.host_only) setControlGiven(true);
    const here = new Set(telemetry.guests?.map((guest) => guest.slot));
    friendsState.setSlotPermissions(Object.fromEntries([...now.slots.entries()].filter(([slot]) => here.has(slot))));
    social.answered(slot);
  }
  const gameOverlay = useGameOverlay(telemetry.phase === "connected" && canHost, telemetry.role === "host", social, voice, telemetry.rtt_ms, hardware.fps,
    { shown: config.customization.statsOverlay, show: (statsOverlay) => updateCustomization({ statsOverlay }) }, setUiError);
  const pressKey = (key: OverlayKey) => {
    if (key !== "mute") {
      if (telemetry.phase === "connected") gameOverlay.press(key);
    } else if (voice.room) voice.setMe({ ...voice.me, muted: !voice.me.muted });
    else if (social.voice.joined) void social.setVoice({ ...social.voice, muted: !social.voice.muted });
  };
  const tools = useStreamTools(telemetry.phase === "connected", social.voice.joined || !!voice.room, pressKey);
  // A picture chosen before the profile had loaded, or that never reached the account, is sent now.
  const pendingAvatar = useRef<string | null | undefined>(undefined);
  useEffect(() => {
    const { profile, setProfile } = friendsState;
    const saved = loadLocalAvatar(profile?.uid);
    const next = pendingAvatar.current !== undefined ? pendingAvatar.current
      : profile?.avatar === undefined && saved ? saved : undefined;
    if (!profile || next === undefined) {
      setLocalAvatar(saved);
      return;
    }
    pendingAvatar.current = undefined;
    saveLocalAvatar(next, profile.uid);
    void updateProfileAvatar(profile, next).then(setProfile)
      .catch((error) => setUiError(`Your picture is only on this device: ${error instanceof Error ? error.message : String(error)}`));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [friendsState.profile?.uid]);
  function handleAvatarChange(next: string | null) {
    setLocalAvatar(next);
    saveLocalAvatar(next, friendsState.profile?.uid);
    if (!friendsState.profile) pendingAvatar.current = next;
  }
  const [dismissedAnnAt, setDismissedAnnAt] = useState<number | null>(() => {
    try {
      const saved = Number(localStorage.getItem("vmax.dismissedAnnouncement") ?? "");
      return Number.isFinite(saved) && saved > 0 ? saved : null;
    } catch { return null; }
  });
  useEffect(() => {
    if (page === "admin" && (!signedIn || !friendsState.isAdmin)) {
      setPage("home");
    }
  }, [page, signedIn, friendsState.isAdmin]);
  /** Waits for the invite of a stream that is just starting. */
  const onceHosting = useRef<{ since: number; send: (invite: string) => void }[]>([]);
  function withInvite(send: (invite: string) => void, start: () => void = () => void handleStartHost()) {
    if (hostInvite) return send(hostInvite);
    onceHosting.current.push({ since: Date.now(), send });
    if (!hostingNow) start();
  }
  /**
   * A link for one friend, once, with what that friend may use. The app of a guest can say any name,
   * so the limits have to come with the link.
   * shortcut: only Auto hosting has such links; the older connections send their one full link.
   */
  async function friendInvite(friendUid: string, invite: string) {
    if (!invite.startsWith("vmax://join/auto?")) return invite;
    const friend = friendsState.friends.find((item) => item.uid === friendUid);
    // Nobody sits at a PC that started by itself, so watching first would last forever there.
    const limits = friendLimits(friend?.permissions ?? DEFAULT_FRIEND_PERMISSIONS, watchFirst && !wakeSession.current, guestControllerOnly);
    return invoke<string>("one_time_invite", { minutes: 2, limits });
  }
  function inviteToPc(friend: Friend) {
    const me = friendsState.profile;
    if (!me) return;
    withInvite((invite) => void friendInvite(friend.uid, invite).then((link) => inviteFriend(me, friend.uid, link)).then(() => notify(`${friend.name} is invited to this PC`),
      (error) => setUiError(`Could not invite ${friend.name}: ${String(error)}`)));
  }
  /** The friend this device calls, and how many were in the voice chat before. */
  const [outgoing, setOutgoing] = useState<{ name: string; before: number } | null>(null);
  const inVoice = voice.room ? voice.room.people.filter((person) => person.name).length : null;
  useEffect(() => {
    // They came, or this device left.
    if (outgoing && (inVoice === null || inVoice > outgoing.before)) setOutgoing(null);
  }, [outgoing, inVoice]);
  useEffect(() => {
    if (!outgoing) return;
    const timer = window.setTimeout(() => { setOutgoing(null); notify(`${outgoing.name} did not answer`); }, 30_000);
    return () => window.clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [outgoing]);
  async function callFriend(friend: Friend) {
    const me = friendsState.profile;
    const room = voice.room ?? await voice.join();
    setPage("voice");
    if (!me || !room) return;
    await inviteFriend(me, friend.uid, room.link).then(() => {
      notify(`Calling ${friend.name}`);
      setOutgoing({ name: friend.name, before: room.people.filter((person) => person.name).length });
    }, (error) => setUiError(`Could not call ${friend.name}: ${String(error)}`));
  }
  function allowKnock(request: Knock, start?: () => void) {
    const me = friendsState.profile;
    if (!me) return;
    answeredKnocks.current.add(knockId(request));
    friendsState.setKnocks((previous) => previous.filter((item) => item.friendUid !== request.friendUid));
    withInvite((invite) => void friendInvite(request.friendUid, invite).then((link) => grantKnock(me, request, link))
      .catch((error) => setUiError(`Could not let ${request.name} in: ${String(error)}`)), start);
  }
  // Friends who need no approval are answered at once, as long as their link can carry their limits.
  const needsNoAnswer = (request: Knock) => config.network.protocol === "auto"
    && (hostInvite ? hostInvite.startsWith("vmax://join/auto?") : !!wakeLink && !busy && !isSessionActive)
    && friendsState.friends.some((friend) => friend.uid === request.friendUid && friend.status === "accepted" && friend.permissions.autoJoin);
  useEffect(() => {
    // Starting for them works like a wake request: hosting ends when they leave.
    knocks.filter(needsNoAnswer).forEach((request) => allowKnock(request, () => onWakeRequest.current()));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [friendsState.knocks, friendsState.friends, hostInvite, wakeLink, busy, isSessionActive]);
  useEffect(() => {
    if (!hostInvite) return;
    // A start that failed must not send its invites with a much later one.
    onceHosting.current.splice(0).forEach(({ since, send }) => { if (Date.now() - since < 60_000) send(hostInvite); });
  }, [hostInvite]);
  async function connectToFriend(invite: string) {
    if (hasTauriRuntime() && friendsState.profile) {
      await invoke("set_viewer_label", { label: friendsState.profile.name }).catch(() => {});
    }
    let code = invite;
    if (code.startsWith("vmax://wake")) code = await invoke<string>("wake_device", { link: code });
    friendJoin.current = true;
    await handleJoin({ code });
  }
  // Each page opens at its top.
  useEffect(() => { document.querySelector(".vmax-workspace-content")?.scrollTo({ top: 0 }); }, [page]);
  // Hosting always opens on the Host page, where its controls are.
  useEffect(() => { if (view === "hosting") setPage("sessions"); }, [view]);
  const sessionStatus = view === "streaming"
    ? isConnected ? "Viewing a stream" : "Connecting"
    : view === "hosting"
      ? isConnected ? `Hosting live · ${activePlayers}/4` : "Hosting · waiting"
      : "Ready";

  // A PC shares its live invite, or its wake link while idle, with the account's other devices.
  const publishedInvite = hostInvite ?? wakeLink;
  useEffect(() => {
    if (!signedIn || !canHost) return;
    const publish = () => void invoke("account_publish_device", { deviceId: thisDevice.current, invite: publishedInvite }).catch(() => {});
    const timer = window.setTimeout(publish, 500);
    // Heartbeat: other devices treat an entry older than DEVICE_STALE_SECONDS as offline.
    const heartbeat = publishedInvite ? window.setInterval(publish, 5 * 60_000) : undefined;
    return () => { window.clearTimeout(timer); window.clearInterval(heartbeat); };
  }, [signedIn, canHost, publishedInvite]);

  // Always available: listen for wake requests (no capture, no encoder) instead of hosting.
  useEffect(() => {
    if (!canHost || !hasTauriRuntime()) return;
    if (!signedIn || !alwaysAvailable) {
      setWakeLink(null);
      void invoke("wake_listen", { on: false }).catch(() => {});
      return;
    }
    let retry: number | undefined;
    let current = true;
    const start = () => void invoke<string | null>("wake_listen", { on: true })
      .then((link) => { if (current) setWakeLink(link); })
      .catch(() => { if (current) retry = window.setTimeout(start, 30_000); });
    start();
    return () => { current = false; window.clearTimeout(retry); };
  }, [canHost, signedIn, alwaysAvailable]);

  // A device asked to connect: host now. The listener replies with the invite.
  const onWakeRequest = useRef<() => void>(() => {});
  onWakeRequest.current = () => {
    if (busy || isSessionActive) return;
    const session: { sawGuest: boolean; hosting?: boolean; timer?: number } = { sawGuest: false };
    // Nobody joined (the device gave up): stop again.
    session.timer = window.setTimeout(() => { if (wakeSession.current === session && !session.sawGuest) void handleStop(); }, 120_000);
    wakeSession.current = session;
    void handleStartHost(true);
  };
  useEffect(() => {
    if (!hasTauriRuntime()) return;
    const unlisten = listen("vmax://wake-request", () => onWakeRequest.current());
    return () => { void unlisten.then((stop) => stop()).catch(() => {}); };
  }, []);
  // The tray icon's menu.
  const onTrayToggle = useRef<() => void>(() => {});
  onTrayToggle.current = () => {
    if (busy) return;
    if (hostingNow || hostStarting) void handleStop();
    else if (isSessionActive) setUiError("Leave the stream you are watching before hosting.");
    else void handleStartHost();
  };
  useEffect(() => {
    if (!hasTauriRuntime()) return;
    const toggle = listen("vmax://toggle-host", () => onTrayToggle.current());
    const failed = listen<string>("vmax://tray-error", ({ payload }) => setUiError(payload));
    return () => { for (const unlisten of [toggle, failed]) void unlisten.then((stop) => stop()).catch(() => {}); };
  }, []);
  // The guest left: stop hosting after a grace period that covers a quick reconnect.
  useEffect(() => {
    const session = wakeSession.current;
    if (!session) return;
    if (telemetry.role !== "host") {
      if (session.hosting) { // Stopped by hand or by a timer.
        window.clearTimeout(session.timer);
        wakeSession.current = null;
      }
      return;
    }
    session.hosting = true;
    if (telemetry.phase === "connected") {
      session.sawGuest = true;
      window.clearTimeout(session.timer);
      return;
    }
    if (!session.sawGuest) return;
    window.clearTimeout(session.timer);
    session.timer = window.setTimeout(() => { if (wakeSession.current === session) void handleStop(); }, 60_000);
  }, [telemetry.phase, telemetry.role]);

  async function connectToDevice(device: AccountDevice) {
    if (!device.invite) return;
    let invite = device.invite;
    if (invite.startsWith("vmax://wake")) {
      setUiError(null);
      setWakingDevice(device.id);
      try {
        // One of these next to a sleeping PC can wake it.
        const helpers = otherDevices.filter((other) => other.id !== device.id && deviceReady(other) && other.invite?.startsWith("vmax://wake")).map((other) => other.invite);
        invite = await invoke<string>("wake_device", { link: invite, helpers });
      } catch (error) {
        setUiError(`Could not wake ${device.name}: ${String(error)}`);
        return;
      } finally {
        setWakingDevice(null);
      }
    }
    void handleJoin({ code: invite });
  }

  async function refreshAccountDevices() {
    if (!signedIn) return;
    try {
      const devices = await invoke<AccountDevice[]>("account_devices");
      setAccountDevices(devices);
      setAccountDevicesError(null);
    } catch (error) {
      setAccountDevicesError(String(error));
    }
  }
  useEffect(() => {
    if (!signedIn || page !== "home" || view !== "lobby") return;
    void refreshAccountDevices();
    const timer = window.setInterval(() => void refreshAccountDevices(), 30_000);
    return () => window.clearInterval(timer);
  }, [signedIn, page, view]);

  // An expired sign-in is forgotten by the backend: show the sign-in form again instead of the same error.
  useEffect(() => {
    if (!signedIn || !(friendsState.error || accountDevicesError)) return;
    void refreshAccount().then((status) => {
      if (status?.configured && !status.signed_in) notify("Your sign-in has expired. Sign in again.");
    });
  }, [signedIn, friendsState.error, accountDevicesError]);

  // Account settings: on sign-in take the account's copy if it is newer, then upload every change.
  const settingsSynced = useRef<string | null>(null);
  const [settingsReady, setSettingsReady] = useState(false);
  const configRef = useRef(config);
  configRef.current = config;
  useEffect(() => {
    setSettingsReady(false);
    settingsSynced.current = null;
    if (!signedIn) return;
    let cancelled = false;
    void invoke<{ settings: string; updated: number } | null>("account_load_settings").then((cloud) => {
      if (cancelled) return;
      const localUpdated = Number(localStorage.getItem("vmax.settingsUpdated") ?? 0);
      if (cloud && cloud.updated > localUpdated) {
        const local = configRef.current.network;
        const next = parseConfig(cloud.settings);
        const merged = { ...next, network: { ...next.network, turnServer: local.turnServer, turnUsername: local.turnUsername, turnPassword: local.turnPassword, qosEnabled: local.qosEnabled, qosAutoFallback: local.qosAutoFallback } };
        settingsSynced.current = cloudSettingsJson(merged);
        localStorage.setItem("vmax.settingsUpdated", String(cloud.updated));
        replaceConfig(merged);
      } else {
        settingsSynced.current = "";
      }
      setSettingsReady(true);
    }).catch(() => { /* Offline: keep local settings and retry on the next sign-in. */ });
    return () => { cancelled = true; };
  }, [signedIn, replaceConfig]);
  useEffect(() => {
    if (!signedIn || !settingsReady || settingsSynced.current === null) return;
    const json = cloudSettingsJson(config);
    if (json === settingsSynced.current) return;
    const timer = window.setTimeout(() => {
      const updated = Math.floor(Date.now() / 1000);
      void invoke("account_save_settings", { settings: json, updated }).then(() => {
        settingsSynced.current = json;
        try { localStorage.setItem("vmax.settingsUpdated", String(updated)); } catch { /* Next change retries. */ }
      }).catch(() => {});
    }, 3000);
    return () => window.clearTimeout(timer);
  }, [signedIn, settingsReady, config]);

  function setAlwaysOn(on: boolean) {
    setAlwaysAvailable(on);
    storeFlag("vmax.alwaysAvailable", on);
  }

  async function updateSavedConnections(update: SavedConnectionUpdate) {
    const next = await invoke<SavedConnections>("update_saved_connections", { update });
    setSaved(next);
  }

  function openSettings(tab: SettingsTab = "general") {
    setSettingsTab(tab);
    setSettingsOpen(true);
  }

  function openSessions() {
    setPage("sessions");
    setMode(defaultMode);
    setJoinTab("invite");
  }

  useEffect(() => {
    if (dropRetries === null || dropRetries >= 5 || !lastJoin || settingsOpen || qrOpen || busy || isSessionActive || view !== "lobby") return;
    let started = false;
    const rejoin = () => {
      if (started || stopping.current) return;
      started = true;
      setDropRetries(dropRetries + 1);
      rejoinInFlight.current = true;
      try {
        rejoinLastStream();
      } finally {
        rejoinInFlight.current = false;
      }
    };
    const timer = window.setTimeout(rejoin, 1_000 * 2 ** dropRetries);
    window.addEventListener("online", rejoin);
    return () => {
      window.clearTimeout(timer);
      window.removeEventListener("online", rejoin);
    };
  }, [dropRetries, lastJoin, settingsOpen, qrOpen, busy, isSessionActive, view]);

  // Scan automatically the first time the Discover tab is opened, and refresh
  // whenever the session returns to idle so the list reflects live hosts.
  useEffect(() => {
    if (joinTab === "discover" && mode === "join" && !isSessionActive && !busy) {
      void runDiscoveryScan();
    }
    // Intentionally narrow: only re-scan when the tab opens or the session resets.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [joinTab, mode, isSessionActive]);

  async function pasteInvite() {
    try {
      const text = await navigator.clipboard.readText();
      if (text.trim()) {
        setInviteInput(readInvite(text));
        setUiError(null);
      }
    } catch {
      document.getElementById("vmax-invite")?.focus();
      setUiError(isAndroid ? "Touch and hold the invite field to paste." : "Use Ctrl+V in the invite field.");
    }
  }

  const wants = isConnected && view === "hosting" ? social.wants : [];
  const guestLabel = (slot: number) => telemetry.guests?.find((guest) => guest.slot === slot)?.name ?? `Player ${slot + 1}`;
  const asking = !!viewerRequest || (isConnected && view === "hosting" && screenRequests.length > 0) || knocks.length > 0 || calls.length > 0 || wants.length > 0 || !!voiceAsk;
  // Someone waits for a yes: say so outside the window too, once for each of them.
  const waitingFor = viewerRequest ? "Someone wants to connect" : calls.length > 0 ? `${calls[calls.length - 1].name} ${COMES[calls[calls.length - 1].kind === "invite" ? "invite" : "voice"]}`
    : knocks.length > 0 ? `${knocks[knocks.length - 1].name} wants to connect`
    : wants.length > 0 ? `${guestLabel(wants[0])} asks for control`
    : view === "hosting" && screenRequests.length > 0 ? "A guest wants to change the screen" : null;
  useEffect(() => {
    if (waitingFor && hasTauriRuntime()) void invoke("notify_if_away", { title: waitingFor, body: "Open Desklasso to answer." }).catch(() => {});
  }, [waitingFor, viewerRequest]);

  // Whoever comes to this PC, and every new friend request, is said once.
  const tellIfAway = (title: string, body: string) => { if (hasTauriRuntime()) void invoke("notify_if_away", { title, body }).catch(() => {}); };
  const guestsTold = useRef(new Map<number, number>());
  guestCame.current = (slot) => {
    // A connection that breaks and comes back is not a new guest.
    if (telemetry.role !== "host" || Date.now() - (guestsTold.current.get(slot) ?? 0) < 60_000) return;
    guestsTold.current.set(slot, Date.now());
    // Their name arrives a moment later.
    window.setTimeout(() => tellIfAway(`${guestNow.current(slot)} is connected to this PC`, "Open Desklasso to see or change what they can control."), 2_000);
  };
  guestNow.current = guestLabel;
  const [requestsTold, setRequestsTold] = useSaved<string[]>("vmax.requestsTold", []);
  const requests = friendsState.friends.filter((friend) => friend.status === "incoming");
  const requestKey = requests.map((friend) => friend.uid).join();
  useEffect(() => {
    const fresh = requests.filter((friend) => !requestsTold.includes(friend.uid));
    if (fresh.length === 0) return;
    tellIfAway(fresh.length === 1 ? `${fresh[0].name} wants to be friends` : `${fresh.length} people want to be friends`, "Open Desklasso to answer.");
    setRequestsTold(requests.map((friend) => friend.uid));
  }, [requestKey]);

  // Rings until someone answers. A call that comes in is more urgent than one that goes out.
  const ringing = !voice.options.tones ? null
    : calls.length > 0 ? `incoming ${calls[calls.length - 1].friendUid}:${calls[calls.length - 1].at}` : outgoing ? "outgoing" : null;
  useEffect(() => {
    if (ringing === null) return;
    ring(ringing === "outgoing" ? "outgoing" : "incoming");
    return () => ring(null);
  }, [ringing]);

  const connectedRole = isConnected ? telemetry.role : null;
  const sharing = canShare ? { on: hostingNow && sharedInVoice, busy: busy || hostStarting, start: shareInVoice, stop: () => void handleStop() } : null;
  const goTo = (next: Page) => {
    setSettingsOpen(false);
    if (next === "sessions") openSessions();
    else setPage(next);
    if (next === "home" || next === "friends") setMode("join");
  };
  const bigPicture = () => { setSettingsOpen(false); setMini(false); };
  const showVoice = (tab: "stage" | "chat") => { setVoiceTab(tab); goTo("voice"); };
  const canWatch = !busy && !isSessionActive;
  const copyLink = (link: string) => void navigator.clipboard.writeText(webInvite(link)).then(() => notify("Link copied."), () => setUiError("Could not copy the link."));
  const refreshAll = () => {
    void friendsState.refresh(true);
    void refreshAccountDevices();
    void runDiscoveryScan();
  };
  const muteItem: MenuEntry = { label: voice.me.muted ? "Unmute" : "Mute", icon: voice.me.muted ? <MicOff size={16} /> : <Mic size={16} />, keys: "Ctrl+Shift+F9", run: () => voice.setMe({ ...voice.me, muted: !voice.me.muted }) };
  const deafenItem: MenuEntry = { label: voice.me.deafened ? "Hear others" : "Deafen", icon: voice.me.deafened ? <HeadphoneOff size={16} /> : <Headphones size={16} />, run: () => voice.setMe({ ...voice.me, deafened: !voice.me.deafened }) };
  const shareItem: MenuEntry[] = sharing && voice.room ? [{ label: sharing.on ? "Stop sharing" : "Share screen", icon: sharing.on ? <ScreenShareOff size={16} /> : <MonitorUp size={16} />, disabled: sharing.busy, run: sharing.on ? sharing.stop : sharing.start }] : [];
  const leaveItem: MenuEntry = { label: "Leave voice", icon: <PhoneOff size={16} />, danger: true, disabled: voice.busy, run: () => void voice.leave() };
  const voiceItems: MenuEntry[] = voice.room
    ? [muteItem, deafenItem, ...shareItem, { label: "Copy the voice chat’s link", icon: <Copy size={16} />, run: () => copyLink(voice.room!.link) }, { label: "Open the chat", icon: <Hash size={16} />, run: () => showVoice("chat") }, leaveItem]
    : [{ label: "Start a voice chat", icon: <Mic size={16} />, disabled: voice.busy, run: () => { showVoice("stage"); void voice.join(); } }];
  const hostItems: MenuEntry[] = !canShare ? [] : hostingNow
    ? [...hostInvite ? [{ label: "Copy the stream’s invite", icon: <Copy size={16} />, run: () => copyLink(hostInvite) }] : [], { label: "Stop hosting", icon: <Square size={16} />, danger: true, run: () => void handleStop() }]
    : [{ label: "Host this device", icon: <Radio size={16} />, disabled: busy || isSessionActive, run: () => { openSessions(); void handleStartHost(); } }];
  const appMenu = (): MenuEntry[] => [
    { label: "Refresh", icon: <RefreshCw size={16} />, run: refreshAll },
    { label: "Quick switcher", icon: <Search size={16} />, keys: "Ctrl+K", run: () => setDialog("switcher") },
    "line", ...voiceItems, ...hostItems, "line",
    { label: "More options", icon: <SlidersHorizontal size={16} />, items: [
      { label: "Show people and connection", icon: <PanelRight size={16} />, checked: drawerOpen, run: () => setDrawerOpen(!drawerOpen) },
      { label: "Call sounds", icon: <Bell size={16} />, checked: voice.options.tones, run: () => voice.change({ tones: !voice.options.tones }) },
      ...canHost ? [{ label: "Disable stream previews", icon: <Image size={16} />, checked: !voice.options.previews, run: () => voice.change({ previews: !voice.options.previews }) }] : [],
      { label: "Appearance", icon: <Palette size={16} />, run: () => goTo("appearance") },
    ] },
    { label: "Advanced", icon: <Wifi size={16} />, items: [
      { label: "Video settings", run: () => openSettings("video") },
      { label: "Network settings", run: () => openSettings("network") },
      { label: "Relays", run: () => openSettings("relay") },
      { label: "Copy diagnostics", run: () => void appReport().then((report) => navigator.clipboard.writeText(report)).then(() => notify("Diagnostics copied."), (error) => setUiError(String(error))) },
      // A stream would lose its picture.
      { label: "Reload this window", disabled: isSessionActive || busy, run: () => window.location.reload() },
    ] },
    { label: "Shortcut keys", icon: <Keyboard size={16} />, keys: "Ctrl+/", run: () => setDialog("shortcuts") },
    { label: "Settings", icon: <Settings size={16} />, run: () => openSettings() },
  ];
  const personMenu = (event: ReactMouseEvent<HTMLElement>, person: RoomPerson | null) => person
    ? openMenu(event, [
      ...person.streaming ? [{ label: "Watch stream", icon: <MonitorPlay size={16} />, disabled: !canWatch || !person.connected || voice.asked !== null, run: () => void voice.watch(person.id) }] : [],
      { label: "Volume", icon: <Volume2 size={16} />, slider: { value: voice.volumes[person.id] ?? 100, max: 200, change: (percent) => voice.setVolume(person.id, percent) } },
      { label: "Open the chat", icon: <Hash size={16} />, run: () => showVoice("chat") },
    ], roomName(person))
    : openMenu(event, [
      muteItem, deafenItem, ...shareItem, "line",
      { label: "Voice settings", icon: <AudioLines size={16} />, run: () => openSettings("audio") },
      ...voice.room ? [leaveItem] : [],
    ], voice.name ?? "You");
  const joinable = (friend: Friend) => friend.voice && !sameRoom(friend.voice, voice.room?.link) ? friend.voice : null;
  const friendItems = (friend: Friend): MenuEntry[] => {
    const link = joinable(friend);
    return [
      ...link ? [{ label: "Join their voice chat", icon: <Mic size={16} />, disabled: voice.busy, run: () => { showVoice("stage"); void voice.join(link); } }] : [],
      ...friend.online && friend.canVoice ? [{ label: "Call", icon: <PhoneCall size={16} />, disabled: voice.busy, run: () => void callFriend(friend) }] : [],
      ...friend.computers.flatMap((computer) => computer.invite && computer.state !== "offline" ? [{ label: `Connect to ${computer.name}`, icon: <Monitor size={16} />, disabled: !canWatch, run: () => void connectToFriend(computer.invite!).catch((error) => setUiError(String(error))) }] : []),
      { label: "Open Friends", icon: <Users size={16} />, run: () => goTo("friends") },
    ];
  };
  const places = (): Place[] => {
    const here: [Page, string][] = [["home", "Connect"], ...canShare ? [["sessions", "Host"] as [Page, string]] : [], ["friends", "Friends"], ["preview", "Stream preview"], ["appearance", "Appearance"]];
    const items = (entries: MenuEntry[], kind: string): Place[] => entries.flatMap((entry) => entry === "line" || entry.disabled ? [] : entry.items ? items(entry.items, entry.label)
      : entry.run ? [{ id: `${kind}-${entry.label}`.replace(/\W+/g, "-"), label: entry.label, kind, run: entry.run }] : []);
    return [
      ...here.map(([id, label]) => ({ id: `page-${id}`, label, kind: "Page", run: () => goTo(id) })),
      { id: "page-stage", label: "Voice chat", kind: "Page", run: () => showVoice("stage") },
      ...voice.room ? [{ id: "page-chat", label: "Chat", kind: "Voice chat", run: () => showVoice("chat") }] : [],
      ...canWatch ? voice.room?.people.filter((person) => person.streaming && person.connected).map((person) => ({ id: `watch-${person.id}`, label: `Watch ${roomName(person)}`, kind: "Live", run: () => void voice.watch(person.id) })) ?? [] : [],
      ...friendsState.friends.filter((friend) => friend.status === "accepted").flatMap((friend) => items(friendItems(friend).slice(0, -1), friend.name).map((place) => ({ ...place, id: `friend-${friend.uid}-${place.id}`, label: `${friend.name}: ${place.label}`, kind: "Friend" }))),
      ...canWatch ? otherDevices.filter(deviceReady).map((device) => ({ id: `device-${device.id}`, label: device.name, kind: "My device", run: () => void connectToDevice(device) })) : [],
      ...mini ? [{ id: "stream-big", label: "Back to the stream", kind: "Stream", run: bigPicture }] : [],
      ...items(appMenu().filter((entry) => entry === "line" || entry.label !== "Quick switcher"), "Action"),
    ];
  };
  // The whole window answers the right button, except where something inside already did.
  const windowKeys = useRef({ menu: (_: MouseEvent) => {}, key: (_: KeyboardEvent) => {} });
  windowKeys.current = {
    menu: (event) => {
      if (event.defaultPrevented) return;
      if (shellShown) openMenu(event, appMenu());
      else event.preventDefault();
    },
    key: (event) => {
      if (!shellShown || !(event.ctrlKey || event.metaKey) || event.shiftKey || event.altKey) return;
      const next = event.key.toLowerCase() === "k" ? "switcher" : event.key === "/" ? "shortcuts" : null;
      if (!next) return;
      event.preventDefault();
      setDialog(dialog === next ? null : next);
    },
  };
  useEffect(() => {
    const menu = (event: MouseEvent) => windowKeys.current.menu(event);
    const key = (event: KeyboardEvent) => windowKeys.current.key(event);
    window.addEventListener("contextmenu", menu);
    window.addEventListener("keydown", key, true);
    return () => {
      window.removeEventListener("contextmenu", menu);
      window.removeEventListener("keydown", key, true);
    };
  }, []);

  /** The host's own side enforces what this chooses. */
  async function chooseRole(slot: number, role: GuestRole) {
    if (role === "voice_only") await invoke("remove_guest", { slot });
    else await giveControl(slot, role === "controller");
  }
  const guestsHere = connectedRole === "host" ? (telemetry.guests ?? []).map((guest) => {
    const may = friendsState.slotPermissions[guest.slot] ?? guest.limits;
    const controls = !hostOnlyNow && !chromebook && (may ? may.keyboard || may.mouse || may.controller : !watchFirst);
    return { ...guest, role: controls ? "controller" as const : "viewer" as const };
  }) : [];
  const streamNumbers: [string, string][] = !connectedRole ? [] : [
    ["Ping", livePingMs > 0 ? `${Math.round(livePingMs)} ms` : "—"],
    ["Bitrate", telemetry.media_bitrate_mbps ? `${telemetry.media_bitrate_mbps.toFixed(1)} Mbps` : "—"],
    ["Codec", codecFromPipeline(hardware.pipelineLabel) || "—"],
    ["Path", connectionPathLabel(telemetry.connection_path, telemetry.relayed)],
    ["Lost", `${(telemetry.peer_packet_loss_pct ?? telemetry.packet_loss_pct).toFixed(1)}%`],
    ...(hardware.skippedFps ? [["Left out", `${hardware.skippedFps} / s`] as [string, string]] : []),
  ];
  const showsDrawer = !!voice.room || !!connectedRole;
  const reached = voiceStats?.people.flatMap((person) => person.rtt_ms === null ? [] : [person.rtt_ms]) ?? [];
  const dockStatus = connectedRole ? { text: livePingMs > 0 ? `Streaming · ${Math.round(livePingMs)} ms` : "Streaming", good: true }
    : voice.room ? { text: reached.length ? `Voice · ${Math.round(Math.max(...reached))} ms` : "Voice connected", good: true }
    : { text: hostingNow ? "Hosting" : "Not connected", good: hostingNow };

  const titleBar = (
    <TitleBar
      settingsOpen={settingsOpen}
      onOpenSettings={() => openSettings()}
      account={account?.configured ? {
        email: account.email,
        signedIn,
        name: friendsState.profile?.name ?? null,
        avatar: myAvatar,
        badge: friendsState.profile?.badge ?? null,
      } : null}
      onOpenAccount={() => openSettings("account")}
      updateVersion={isSessionActive ? null : update?.version ?? null}
      onOpenUpdate={() => openSettings("general")}
      status={sessionStatus}
      live={isSessionActive}
      onOpenAppearance={() => {
        if (!shellShown) openSettings("customization");
        else setPage("appearance");
      }}
      drawer={shellShown && showsDrawer ? { open: drawerOpen, toggle: () => setDrawerOpen(!drawerOpen) } : null}
    />
  );

  return (
    <>
      {showFirstRun && (
        <FirstRun canHost={canHost} google={!!account?.google} onDone={(nowSignedIn, keepAvailable) => {
          storeFlag("vmax.firstRunDone", true);
          setShowFirstRun(false);
          if (keepAvailable) setAlwaysOn(true);
          if (nowSignedIn) void refreshAccount();
        }} />
      )}
      {(social.dropping || roomChat.dropping) && <div className="vmax-drop-hint" data-native-video-overlay role="status">Drop to offer it to everyone here</div>}
      {uiError && (
        <div role="alert" data-native-video-overlay data-stream-controls className="vmax-toast">
          <span>{uiError}</span>
          <CopyReportButton key={uiError} problem={uiError} />
          <button type="button" className="vmax-icon-button" aria-label="Dismiss" onClick={() => {
            setUiError(null);
            setTelemetry((now) => now.last_error ? { ...now, last_error: null } : now);
          }}><X size={15} /></button>
        </div>
      )}
      {qosWarning && !qosWarningSeen && !uiError && (
        <div role="status" data-native-video-overlay data-stream-controls className="vmax-toast" data-kind="warning">
          <span>{qosStatus?.state === "fallback"
            ? "The connection got worse with high packet priority on, so Desklasso stopped marking packets."
            : "The connection got worse after high packet priority came on. Your router or provider may be dropping marked packets."}</span>
          <button type="button" className="vmax-secondary" onClick={() => updateNetwork({ qosEnabled: false })}>Disable QoS</button>
          <button type="button" className="vmax-icon-button" aria-label="Dismiss" onClick={() => setQosWarningSeen(true)}><X size={15} /></button>
        </div>
      )}
      <div role="log" aria-label="Player activity" className="pointer-events-none fixed inset-x-4 top-14 z-[80] flex flex-col items-end gap-2">
        {playerNotices.map(({ id, text }) => (
          <div key={id} data-native-video-overlay className="max-w-sm break-words rounded-lg border border-zinc-700 bg-zinc-950 px-3 py-2 text-sm text-zinc-100 shadow-lg">
            {text}
          </div>
        ))}
      </div>
      {update && !updateDismissed && !isStreaming && !busy && !settingsOpen && !asking && (
        <aside role="status" className="fixed z-[60] bottom-4 left-4 max-w-[calc(100vw-2rem)] space-y-3 rounded-xl border border-zinc-700 bg-zinc-950 p-4 text-sm text-zinc-100 shadow-xl">
          <h2 className="font-semibold">Desklasso {update.version} is {update.ready ? "ready" : "available"}</h2>
          {update.ready ? <p>It starts the next time you open Desklasso.</p> : update.installable && <p>{INSTALL_NOTE}</p>}
          <div className="vmax-chip-row">
            <UpdateButton update={update} installing={updateInstalling} sessionActive={isSessionActive}
              onInstall={() => void installUpdate()} onRestart={restartToUpdate} />
            <button type="button" className="vmax-secondary" onClick={() => setUpdateDismissed(true)}>Later</button>
          </div>
        </aside>
      )}
      {asking && <div data-native-video-overlay data-stream-controls className="vmax-requests">
      {viewerRequest && (
        <aside role="alertdialog" aria-label="Viewer wants to connect" className="space-y-3 rounded-xl border border-zinc-700 bg-zinc-950 p-4 text-sm text-zinc-100 shadow-xl">
          <h2 className="font-semibold">Someone wants to connect</h2>
          {viewerRequest.pin && <>
            <output aria-label="Their number" className="vmax-pin">{viewerRequest.pin}</output>
            <p>Their screen shows this number. If it’s different, deny them.</p>
          </>}
          <p>If you allow them, they see this screen and {hostOnlyNow || watchFirst ? "can only watch" : guestControllerOnly ? "can use a controller" : "can use the keyboard, mouse and controller"}.</p>
          <div className="vmax-chip-row">
            <button type="button" className="vmax-primary" onClick={() => { setViewerRequest(null); void invoke("answer_join_request", { allow: true }).catch((error) => setUiError(String(error))); }}>Allow</button>
            <button type="button" className="vmax-secondary" onClick={() => { setViewerRequest(null); void invoke<boolean>("answer_join_request", { allow: false }).then((perViewer) => { if (!perViewer) void handleStop(); }, () => void handleStop()); }}>Deny</button>
          </div>
        </aside>
      )}
      {isConnected && view === "hosting" && screenRequests.length > 0 && (
        <aside role="alertdialog" aria-label="Guest wants to change the screen" className="space-y-3 rounded-xl border border-zinc-700 bg-zinc-950 p-4 text-sm text-zinc-100 shadow-xl">
          <h2 className="font-semibold">{telemetry.guests?.find((guest) => guest.slot === screenRequests[0])?.name ?? `Player ${screenRequests[0] + 1}`} wants to change the screen</h2>
          <p>They can then switch between this PC’s screens until they leave.</p>
          <div className="vmax-chip-row">
            <button type="button" className="vmax-primary" onClick={() => void allowScreens(screenRequests[0], true).catch((error) => setUiError(String(error)))}>Allow</button>
            <button type="button" className="vmax-secondary" onClick={() => void allowScreens(screenRequests[0], false).catch((error) => setUiError(String(error)))}>Don’t allow</button>
          </div>
        </aside>
      )}
      {wants.length > 0 && (
        <aside role="alertdialog" aria-label="Guest asks for control" className="space-y-3 rounded-xl border border-zinc-700 bg-zinc-950 p-4 text-sm text-zinc-100 shadow-xl">
          <h2 className="font-semibold">{guestLabel(wants[0])} asks for control</h2>
          <p>They can then use {guestControllerOnly ? "a controller" : "the keyboard, mouse and controller"} on this PC until you take it back. Ctrl+Shift+Backspace takes it back from everyone.</p>
          <div className="vmax-chip-row">
            <button type="button" className="vmax-primary" onClick={() => void giveControl(wants[0], true).catch((error) => setUiError(String(error)))}>Allow</button>
            <button type="button" className="vmax-secondary" onClick={() => void giveControl(wants[0], false).catch((error) => setUiError(String(error)))}>Don’t allow</button>
          </div>
        </aside>
      )}
      {voiceAsk && (
        <aside role="alertdialog" aria-label="Join a voice chat" className="space-y-3 rounded-xl border border-zinc-700 bg-zinc-950 p-4 text-sm text-zinc-100 shadow-xl">
          <h2 className="font-semibold">Join this voice chat?</h2>
          <p>Everyone there can hear you once you join.</p>
          <div className="vmax-chip-row">
            <button type="button" className="vmax-primary" onClick={() => { setVoiceAsk(null); setPage("voice"); void voice.join(voiceAsk); }}>Join</button>
            <button type="button" className="vmax-secondary" onClick={() => setVoiceAsk(null)}>Cancel</button>
          </div>
        </aside>
      )}
      {calls.length > 0 && (
        <aside aria-label="Calls and invites" className="vmax-knocks vmax-glass-card space-y-3 p-4 text-sm">
          {calls.map((request) => (
            <div key={request.friendUid} className="space-y-2">
              <p><strong>{request.name}</strong> {COMES[request.kind === "invite" ? "invite" : "voice"]}.</p>
              <div className="vmax-chip-row">
                <button type="button" className="vmax-primary" disabled={request.kind === "invite" ? busy || isSessionActive : voice.busy} onClick={() => answerCall(request, true)}>Join</button>
                <button type="button" className="vmax-secondary" onClick={() => answerCall(request, false)}>Decline</button>
              </div>
            </div>
          ))}
        </aside>
      )}
      {knocks.length > 0 && (
        <aside aria-label="Friends asking to connect" className="vmax-knocks vmax-glass-card space-y-3 p-4 text-sm">
          {knocks.map((request) => (
            <div key={request.friendUid} className="space-y-2">
              <p><strong>{request.name}</strong> wants to connect to this PC.</p>
              <p className="vmax-muted">{hostInvite
                ? "Allow lets them in once, with the controls you set for them."
                : "Allow starts hosting and lets them in once, with the controls you set for them."}</p>
              <div className="vmax-chip-row">
                <button type="button" className="vmax-primary" disabled={busy || view === "streaming"} onClick={() => void allowKnock(request)}>Allow</button>
                <button type="button" className="vmax-secondary" onClick={() => {
                  friendsState.setKnocks((previous) => previous.filter((item) => item.friendUid !== request.friendUid));
                  if (friendsState.profile) void declineKnock(friendsState.profile, request.friendUid).catch(() => {});
                }}>Decline</button>
              </div>
            </div>
          ))}
        </aside>
      )}
      </div>}
      <ContextMenu onOpen={setMenuOpen} />
      <StreamCard voice={voice} canWatch={canWatch} />
      {dialog === "switcher" && <QuickSwitcher places={places()} onClose={() => setDialog(null)} />}
      {dialog === "shortcuts" && <ShortcutsDialog tools={tools} onClose={() => setDialog(null)} />}
      {view === "streaming" && (
        <div className={mini ? "vmax-stream-page vmax-mini flex flex-col overflow-hidden bg-black" : "vmax-stream-page flex h-[100dvh] min-h-0 flex-col overflow-hidden bg-black"}
          style={mini ? miniPlayer.style : undefined} onDoubleClick={mini ? (event) => { if (event.target instanceof HTMLCanvasElement) bigPicture(); } : undefined}>
          {!mini && canChangeStreamWindow && !streamFullscreen && monitors.length === 0 && (
            <div data-stream-controls>
              {titleBar}
            </div>
          )}
          <StreamViewer
            connected={isConnected}
            relayed={telemetry.relayed}
            connectionPath={telemetry.connection_path}
            relayReason={telemetry.relay_reason}
            qos={qos}
            resolution={config.video.resolution}
            pingMs={livePingMs}
            activePeerAddr={telemetry?.active_peer_addr}
            packetLossPct={telemetry.peer_packet_loss_pct ?? undefined}
            videoPacketsReceived={telemetry.video_packets_rx ?? 0}
            videoFramesReceived={telemetry.video_frames_rx}
            droppedFrames={telemetry.video_frames_dropped}
            keyframeRequests={telemetry.keyframe_requests ?? 0}
            fecRecoveredShards={telemetry.fec_recovered_shards}
            udpReceiveRingDrops={telemetry.udp_receive_ring_drops ?? 0}
            udpMissingDataPackets={telemetry.udp_missing_data_packets ?? 0}
            networkBitrateMbps={telemetry.media_bitrate_mbps}
            hostTargetBps={telemetry.target_bitrate_bps}
            hardwareCursor={config.network.hardwareCursor}
            nativeFps={hardware.fps}
            viewerSharpness={config.video.viewerSharpness}
            showTelemetryPill={config.customization.statsOverlay}
            controllerOpacity={config.customization.controllerOpacity}
            controllerSize={config.customization.controllerSize}
            settingsOpen={settingsOpen}
            mini={mini}
            onMini={setMini}
            held={held}
            volume={streamSilent ? 0 : streamVolume}
            onVolume={(percent) => { setStreamVolume(percent); setStreamSilent(false); }}
            onShortcuts={() => setDialog("shortcuts")}
            fullscreen={canChangeStreamWindow ? streamFullscreen : undefined}
            onToggleFullscreen={() => setWindowPreference({ fullscreen: !streamFullscreen })}
            monitors={monitors}
            onSpan={canChangeStreamWindow ? setSpanWanted : undefined}
            windowModeError={windowModeError}
            onOpenSettings={() => openSettings()}
            onDisconnect={() => void handleStop()}
            pairingPin={pairingPin}
            social={social}
            gameOverlay={gameOverlay} tools={tools} voice={voice}
            onNotice={notify}
          />
          {mini && <MiniBar player={miniPlayer} name="Watching" silent={streamSilent} onSilent={() => setStreamSilent(!streamSilent)} onOpen={bigPicture} onLeave={() => void handleStop()} />}
        </div>
      )}
      {shellShown && (
        <div className="vmax-shell">
          {titleBar}
          <div className="vmax-workspace" data-drawer={showsDrawer && drawerOpen}>
          <nav className="vmax-nav" aria-label="Main navigation">
            <button type="button" aria-pressed={page === "home"} onClick={() => { setPage("home"); setMode("join"); }}><Link2 size={20} />Connect</button>
            {canShare && <button type="button" aria-pressed={page === "sessions"} onClick={openSessions}><Radio size={20} />Host{view === "hosting" && <span className="vmax-live-dot" data-live="true" aria-label="live" />}</button>}
            <button type="button" aria-pressed={page === "friends"} onClick={() => { setPage("friends"); setMode("join"); }}><Users size={20} />Friends
              {friendsState.friends.some((friend) => friend.status === "incoming") && <span className="vmax-nav-badge" aria-label="new requests">{friendsState.friends.filter((friend) => friend.status === "incoming").length}</span>}</button>
            <button type="button" aria-pressed={page === "voice"} onClick={() => setPage("voice")}><Mic size={20} />Voice
              {roomChat.unread > 0 && <span className="vmax-nav-badge" data-quiet={roomChat.mentioned === 0} aria-label={roomChat.mentioned > 0 ? "messages name you" : "new messages"}>{roomChat.mentioned || roomChat.unread}</span>}</button>
            <button type="button" aria-pressed={page === "preview"} onClick={() => setPage("preview")}><MonitorPlay size={20} /><span>Stream <span className="vmax-nav-long">Preview</span></span></button>
            <button type="button" aria-pressed={page === "appearance"} onClick={() => setPage("appearance")}><Palette size={20} />Appearance</button>
            {signedIn && friendsState.isAdmin && (
              <button type="button" aria-pressed={page === "admin"} onClick={() => setPage("admin")}><Shield size={20} />Admin</button>
            )}
            <VoiceBar voice={voice} onOpen={() => setPage("voice")} />
            <button type="button" className="vmax-rail-more" aria-haspopup="menu" aria-label="Join or start something" title="Join or start something" onClick={(event) => openMenu(event, [
              { label: "Join with a link", icon: <Link2 size={16} />, run: () => { goTo("home"); window.setTimeout(() => document.getElementById("vmax-invite")?.focus()); } },
              ...voice.room ? [] : voiceItems, ...hostItems,
              { label: "Quick switcher", icon: <Search size={16} />, keys: "Ctrl+K", run: () => setDialog("switcher") },
            ])}><Plus size={20} /></button>
          </nav>
          <SideBar voice={voice} friends={friendsState.friends} tab={page === "voice" ? voiceTab : null} onTab={showVoice} unread={roomChat.unread} mentioned={roomChat.mentioned}
            onPerson={personMenu} onFriend={(event, friend) => openMenu(event, friendItems(friend), friend.name)} watchers={hostingNow ? activePlayers : null} onHosting={openSessions}
            sharing={sharing} status={dockStatus} onSettings={() => openSettings()} />
          {view === "hosting" && page === "sessions" ? (
              <HostingDashboard
                telemetry={telemetry}
                qos={qos}
                hardware={hardware}
                pingSamples={sparklineSamples}
                config={config}
                logs={logs}
                busy={busy}
                hostOnlyInput={hostOnlyNow || chromebook}
                watchFirst={watchFirst}
                onControl={giveControl}
                voice={voice}
                watchOnly={chromebook}
                guestControllerOnly={guestControllerOnly}
                exclusiveInput={exclusiveInput}
                onExclusiveInput={async (enabled) => {
                  await invoke("set_exclusive_input", { enabled });
                  setExclusiveInput(enabled);
                }}
                privacy={canHide ? privacy : null}
                onPrivacy={changePrivacy}
                social={social}
                gameOverlay={gameOverlay} tools={tools}
                onToggleHostOnly={async () => {
                  await invoke("set_host_only_input", { enabled: !hostOnlyNow });
                  setHostOnlyInput(!hostOnlyNow);
                  setControlGiven(false);
                }}
                slotPermissions={friendsState.slotPermissions}
                onSlotPermissions={async (slot, permissions) => {
                  await invoke("set_guest_slot_permissions", { slot, ...permissions });
                  friendsState.setSlotPermissions((previous) => ({ ...previous, [slot]: permissions }));
                }}
                screenSlots={screenSlots}
                onScreenSlot={allowScreens}
                onRemoveGuest={async (slot) => { await invoke("remove_guest", { slot }); }}
                friends={friendsState.friends}
                resolutionLabel={config.video.resolution === "native" ? "Native" : config.video.resolution}
                onStopHosting={() => { void handleStop(); }}
              />
          ) : (
          <main className="vmax-lobby vmax-workspace-content">
            <section className="vmax-panel">
              {friendsState.announcement && dismissedAnnAt !== friendsState.announcement.updated && (
                <div className="vmax-announcement" data-kind={friendsState.announcement.kind} role="status">
                  <span className="flex items-start gap-2.5 min-w-0">
                    <Megaphone size={16} className="mt-0.5 shrink-0" aria-hidden="true" />
                    <span className="min-w-0">
                      {friendsState.announcement.title && <strong className="block">{friendsState.announcement.title}</strong>}
                      {friendsState.announcement.body && <span className="block text-xs opacity-90">{friendsState.announcement.body}</span>}
                    </span>
                  </span>
                  <button
                    type="button"
                    className="vmax-icon-button"
                    aria-label="Dismiss announcement"
                    onClick={() => {
                      const stamp = friendsState.announcement?.updated ?? Date.now();
                      setDismissedAnnAt(stamp);
                      try { localStorage.setItem("vmax.dismissedAnnouncement", String(stamp)); } catch { /* ignore */ }
                    }}
                  >
                    <X size={14} />
                  </button>
                </div>
              )}
              {page === "home" && (
                <header className="vmax-home">
                  <div><p className="vmax-kicker">Connect</p><h1>Connect to a computer</h1></div>
                </header>
              )}
              {page === "home" && view === "hosting" && <p className="vmax-status">You are hosting. Stop hosting to connect to another computer.</p>}
              {page === "home" && signedIn && (
                <section className="vmax-form" aria-label="My devices">
                  <div className="vmax-row">
                    <span><strong>My devices{otherDevices.length > 0 && <span className="vmax-chip vmax-chip-accent">{otherDevices.filter(deviceReady).length} ready</span>}</strong><small>Same account, no code needed</small></span>
                    <button type="button" className="vmax-secondary" aria-label="Refresh my devices" onClick={() => void refreshAccountDevices()}><RefreshCw size={16} /></button>
                  </div>
                  {otherDevices.length === 0 && !accountDevicesError && (
                    <p className="vmax-status">Sign in on your other PC to see it here.</p>
                  )}
                  {otherDevices.length > 0 && <div className="vmax-list">{otherDevices.map((device) => (
                    <div className="vmax-computer" key={device.id}>
                      <Monitor size={20} /><div><strong>{device.name}</strong><small>{deviceReady(device) ? "Ready to connect" : wakingDevice === device.id ? "This can take a minute" : deviceAsleep(device) ? "Asleep or off" : "Not hosting right now"}</small></div>
                      <div className="vmax-chip-row">
                        <button type="button" className="vmax-primary" disabled={!(deviceReady(device) || deviceAsleep(device)) || busy || isSessionActive || !!wakingDevice}
                          onClick={() => void connectToDevice(device)}>{wakingDevice === device.id ? "Waking…" : deviceAsleep(device) ? "Wake up" : "Connect"}</button>
                      </div>
                    </div>
                  ))}</div>}
                  {accountDevicesError && <p className="vmax-status">{accountDevicesError}</p>}
                </section>
              )}
              {page === "voice" && (
                <VoicePage voice={voice} stats={voiceStats} chat={roomChat} tab={voice.room ? voiceTab : "stage"} onTab={setVoiceTab} onPerson={personMenu} tools={tools} profile={friendsState.profile} friends={friendsState.friends}
                  guestName={guestName} onGuestName={setGuestName} open={voiceOpen} onOpen={setVoiceOpen}
                  sharing={sharing} canWatch={canWatch} onScan={() => setQrOpen(true)} onCall={callFriend} calling={outgoing !== null} />
              )}
              {page === "friends" && (
                <>
                  <header className="vmax-home">
                    <div><p className="vmax-kicker">Friends</p><h1>Friends</h1><p>See who’s online, connect to their computers in one click, and choose what each friend can control on yours.</p></div>
                  </header>
                  <FriendsPage
                    signedIn={signedIn}
                    accountsAvailable={!!account?.configured}
                    profile={friendsState.profile}
                    onProfile={friendsState.setProfile}
                    onAvatar={handleAvatarChange}
                    friends={friendsState.friends}
                    onFriends={friendsState.setFriends}
                    error={friendsState.blocked !== null
                      ? `An admin blocked this account from friends.${friendsState.blocked ? ` Reason: ${friendsState.blocked}.` : ""} Streaming with an invite link still works.`
                      : friendsState.error}
                    loading={friendsState.loading}
                    onRefresh={friendsState.refresh}
                    canConnect={!busy && !isSessionActive && view === "lobby"}
                    onSignIn={() => openSettings("account")}
                    onInvite={canHost && !busy ? inviteToPc : null}
                    onCall={voice.busy ? null : (friend) => void callFriend(friend)}
                    onConnect={(invite) => connectToFriend(invite)}
                    invites={<>
                      <h2 className="vmax-section-title">Invites</h2>
              {canShare && (
                <section className="vmax-form" aria-label="This computer">
                  <div className="vmax-computer vmax-this-computer">
                    <Monitor size={20} />
                    <div><strong>This computer</strong><small>Share a link or QR code</small></div>
                    <div className="vmax-chip-row">
                      <button type="button" className="vmax-primary" disabled={busy || isSessionActive} onClick={() => void handleStartHost()}><Share2 size={16} /> Share</button>
                    </div>
                  </div>
                </section>
              )}
              {(
                <form className="vmax-form" aria-label="Join a friend" onSubmit={(event) => { event.preventDefault(); if (!busy && !isSessionActive) void handleJoin(); }}>
                  <label htmlFor="vmax-friend-invite">Join with an invite link or code</label>
                  <div className="vmax-field-row vmax-friend-invite-row">
                    <input id="vmax-friend-invite" value={inviteInput} onChange={(event) => setInviteInput(event.target.value)} placeholder="XXXX-XXXX or an invite link" inputMode="url" enterKeyHint="go" autoCapitalize="none" autoCorrect="off" spellCheck={false} disabled={busy || isSessionActive} />
                    <button type="button" className="vmax-secondary" disabled={busy || isSessionActive} onClick={pasteInvite}>Paste</button>
                    <button type="button" className="vmax-secondary" aria-label="Scan QR" title="Scan QR" disabled={busy || isSessionActive} onClick={() => setQrOpen(true)}><ScanLine size={17} /></button>
                    <button type="submit" className="vmax-primary" disabled={busy || isSessionActive || !inviteInput.trim()}><ArrowRight size={17} /> Join</button>
                  </div>
                </form>
              )}
                    </>}
                  />
                </>
              )}
              {(page === "home" || page === "sessions") && (page === "sessions" && mode === "host" ? (
                <>
                  <header className="vmax-home">
                    <div><p className="vmax-kicker">Host</p><h1>{chromebook ? "Share this Chromebook" : "Host this PC"}</h1><p>{config.video.resolution === "native" ? "Native resolution" : config.video.resolution} · {config.video.framerate} FPS</p></div>
                  </header>
                  {chromebook ? (
                    <p className="vmax-status">Guests see your screen. ChromeOS doesn’t let apps pass on their mouse, keyboard or controller, or your Chromebook’s sound.</p>
                  ) : <div className="vmax-group vmax-form">
                    <div className="vmax-row">
                      <span><strong><label htmlFor="vmax-capture-display">Monitor to share</label></strong></span>
                    <div className="vmax-field-row">
                      <select id="vmax-capture-display" value={captureDisplay} disabled={busy || isSessionActive}
                        onChange={(event) => setCaptureDisplay(event.target.value)}>
                        <option value="">Automatic</option>
                        {captureDisplay && !displays.some((display) => display.id === captureDisplay) &&
                          <option value={captureDisplay}>Selected monitor unavailable</option>}
                        {displays.map((display, index) => <option key={display.id} value={display.id}>
                          {display.id.match(/\d+$/)?.[0] ? `Display ${display.id.match(/\d+$/)?.[0]}` : `Monitor ${index + 1}`} · {display.width} × {display.height} ({display.x}, {display.y})
                        </option>)}
                      </select>
                      <button type="button" className="vmax-secondary" aria-label="Refresh monitors" disabled={busy || isSessionActive}
                        onClick={() => void refreshDisplays()}><RefreshCw size={16} /></button>
                    </div>
                    </div>
                    <label className="vmax-row">
                      <span><strong>Match the viewer’s screen</strong><small>Resize to one viewer’s screen</small></span>
                      <input type="checkbox" checked={matchViewerDisplay} disabled={!captureDisplay || busy || isSessionActive}
                        onChange={(event) => setMatchViewerDisplay(event.target.checked)} />
                    </label>
                    {/Windows/i.test(navigator.userAgent) && (
                      <ExtraDisplay driver={virtualDriver} on={virtualDisplay} disabled={busy || isSessionActive} openUrl={openUrl} onError={setUiError}
                        onChange={(on) => { setVirtualDisplay(on); localStorage.setItem("vmax.virtualDisplay", on ? "1" : "0"); }} />
                    )}
                    <label className="vmax-row">
                      <span><strong>Host-only input</strong><small>Guests only watch</small></span>
                      <input type="checkbox" checked={hostOnlyInput} disabled={busy || isSessionActive}
                        onChange={(event) => setHostOnlyInput(event.target.checked)} />
                    </label>
                    <label className="vmax-row">
                      <span><strong>New guests watch first</strong><small>They can ask you for control. Friends too. Hosting that starts by itself ignores this.</small></span>
                      <input type="checkbox" checked={guestsWatchFirst} disabled={hostOnlyInput || busy || isSessionActive}
                        onChange={(event) => setGuestsWatchFirst(event.target.checked)} />
                    </label>
                    {canHide && <>
                      <label className="vmax-row">
                        <span><strong>Hide this screen</strong><small>Black here while someone is connected. They still see it. Win+L and signing in shows it again.</small></span>
                        <input type="checkbox" checked={privacy.hide}
                          onChange={(event) => void changePrivacy({ ...privacy, hide: event.target.checked }).catch((error) => setUiError(String(error)))} />
                      </label>
                      <label className="vmax-row">
                        <span><strong>Lock when guests leave</strong><small>Unless you are using the PC yourself</small></span>
                        <input type="checkbox" checked={privacy.lock}
                          onChange={(event) => void changePrivacy({ ...privacy, lock: event.target.checked }).catch((error) => setUiError(String(error)))} />
                      </label>
                    </>}
                    <label className="vmax-row">
                      <span><strong>Always available</strong><small>{signedIn
                        ? "Your devices and friends can start a session"
                        : "Sign in to use this"}</small></span>
                      <input type="checkbox" checked={alwaysAvailable} onChange={(event) => setAlwaysOn(event.target.checked)} />
                    </label>
                  </div>}
                  {displayError && <p className="vmax-error" role="alert">{displayError}</p>}
                  {!chromebook && <AdminPrompts compact disabled={busy || isSessionActive} />}
                  <button type="button" aria-label="Start hosting" className="vmax-tile vmax-tile-primary" disabled={busy || isSessionActive} onClick={() => void handleStartHost()}>
                    <Globe size={20} /><span>Start hosting<small>Home network or internet</small></span><ArrowRight size={16} />
                  </button>
                </>
              ) : (
                <>
                  <div className="vmax-switch" aria-label="Join method">
                    <button type="button" aria-pressed={joinTab === "invite"} onClick={() => setJoinTab("invite")}><Link2 size={16} /> Invite link</button>
                    <button type="button" aria-pressed={joinTab === "discover"} onClick={() => setJoinTab("discover")}><Wifi size={16} /> Nearby LAN</button>
                  </div>

                  {joinTab === "invite" ? (
                    <form className="vmax-form" onSubmit={(event) => { event.preventDefault(); if (!busy && !isSessionActive) void handleJoin(); }}>
                      <label htmlFor="vmax-invite">Invite link or code</label>
                      <div className="vmax-field-row vmax-invite-row">
                        <input id="vmax-invite" value={inviteInput} onChange={(event) => setInviteInput(event.target.value)} placeholder="XXXX-XXXX or an invite link" inputMode="url" enterKeyHint="go" autoCapitalize="none" autoCorrect="off" spellCheck={false} disabled={busy || isSessionActive} />
                        <button type="button" className="vmax-secondary" disabled={busy || isSessionActive} onClick={pasteInvite}>Paste</button>
                        <button type="button" className="vmax-secondary" aria-label="Scan QR" title="Scan QR" disabled={busy || isSessionActive} onClick={() => setQrOpen(true)}><ScanLine size={17} /></button>
                      </div>
                      {canChangeStreamWindow && (
                        <label className="vmax-inline vmax-viewer-mode">Viewer mode
                          <select aria-label="Viewer mode" value={windowPreference.fullscreen ? "fullscreen" : "windowed"} onChange={(event) => setWindowPreference({ fullscreen: event.target.value === "fullscreen" })}>
                            <option value="windowed">Windowed</option>
                            <option value="fullscreen">Fullscreen</option>
                          </select>
                        </label>
                      )}
                      <button type="submit" className="vmax-primary vmax-join-button" disabled={busy || isSessionActive || !inviteInput.trim()}><ArrowRight size={17} /> Join stream</button>
                    </form>
                  ) : (
                    <div className="vmax-form">
                      <div className="vmax-inline"><span>{scanning ? "Looking for hosts…" : discoveredHosts.length + relayRooms.length ? "Available hosts" : "No hosts found"}</span>
                        <button type="button" className="vmax-secondary" onClick={() => void runDiscoveryScan()} disabled={busy || scanning || isSessionActive}><RefreshCw size={15} /> Refresh</button>
                      </div>
                      {scanError && <p className="vmax-error" role="alert">{scanError}</p>}
                      {discoveredHosts.length + relayRooms.length > 0 && <div className="vmax-list">
                      {discoveredHosts.map((host) => (
                        <button key={host.endpoint + host.code} type="button" className="vmax-device" disabled={busy || isSessionActive} onClick={() => void handleJoin({ code: host.code, endpoint: host.endpoint })}>
                          <Wifi size={17} /><span>{host.name ?? "Desklasso host"}<small>{host.code}</small></span><ArrowRight size={15} />
                        </button>
                      ))}
                      {relayRooms.map((room) => (
                        <button key={room.code} type="button" className="vmax-device" disabled={busy || isSessionActive} onClick={() => void handleJoin({ code: room.code })}>
                          <Globe size={17} /><span>{room.name ?? "Desklasso host"}<small>{room.code}</small></span><ArrowRight size={15} />
                        </button>
                      ))}
                      </div>}
                    </div>
                  )}
                </>
              ))}

              {page === "preview" && (
                <StreamPreview
                  customization={config.customization}
                  onUpdate={updateCustomization}
                  framerate={config.video.framerate}
                  bitrateMbps={config.video.bitrateMbps}
                  streamPalette={streamPalette}
                  onUseAccent={(color) => setAppearance({ ...appearance, accentMode: "custom", accent: color, preset: null })}
                  overlaySide={appearance.overlaySide}
                  onOverlaySide={(overlaySide) => setAppearance({ ...appearance, overlaySide })}
                />
              )}
              {page === "appearance" && (
                <AppearanceStudio
                  appearance={appearance}
                  onChange={setAppearance}
                  wallpaper={wallpaper}
                  onWallpaper={setWallpaper}
                  streamPalette={streamPalette}
                />
              )}
              {page === "admin" && signedIn && friendsState.isAdmin && friendsState.profile && (
                <AdminConsole
                  myUid={friendsState.profile.uid}
                  owner={friendsState.adminRole === "owner"}
                  announcement={friendsState.announcement}
                  onAnnouncement={(next) => {
                    friendsState.setAnnouncement(next);
                    setDismissedAnnAt(null);
                  }}
                  onSelfBadge={(badge) => {
                    friendsState.setProfile((prev) => prev ? { ...prev, badge } : prev);
                  }}
                  onRefreshFriends={() => friendsState.refresh(true)}
                />
              )}
              {busy && <p role="status" className="vmax-status">Connecting…</p>}
              {!uiError && telemetry.last_error && <p role="alert" className="vmax-error">{telemetry.last_error}</p>}
              {lastJoin && !isSessionActive && (
                <button type="button" className="vmax-secondary" disabled={busy} onClick={rejoinLastStream}>Rejoin last stream</button>
              )}

              {(page === "home" || page === "sessions") && <details className="vmax-disclosure">
                <summary><SlidersHorizontal size={16} /> {page === "sessions" && mode === "host" ? "Host options" : "Network and relay options"}<ChevronDown size={15} /></summary>
                <div className="vmax-form vmax-options">
                  <p className="vmax-section-label">Connection</p>
                  <div className="vmax-group">
                    <ConnectionCheck disabled={busy || isSessionActive} />
                    <div className="vmax-row vmax-row-stack">
                      <span><strong><label htmlFor="vmax-endpoint">Relay address</label></strong><small>Finds peers online</small></span>
                      <div className="vmax-field-row">
                        <input id="vmax-endpoint" value={signalingUrl} onChange={(event) => { chooseSignalingUrl(event.target.value); setRelayTestResult(null); }} disabled={busy || isSessionActive || relayTesting} placeholder="ws://127.0.0.1:8787" />
                        <button type="button" className="vmax-secondary" disabled={busy || isSessionActive || relayTesting || !signalingUrl.trim()}
                          onClick={() => void testRelay()}>{relayTesting ? "Testing…" : "Test relay"}</button>
                      </div>
                      {relayTestResult && <p className="vmax-status" role="status">{relayTestResult}</p>}
                    </div>
                    {page === "sessions" && mode === "host" && (
                      <>
                        <label className="vmax-row">
                          <span><strong>Try direct internet</strong><small>Lowest delay</small></span>
                          <input type="checkbox" checked={enableStun} disabled={isSessionActive || useRelayOnly} onChange={(event) => setEnableStun(event.target.checked)} />
                        </label>
                        <label className="vmax-row">
                          <span><strong>Always use the relay</strong><small>Slower, but works on strict networks</small></span>
                          <input type="checkbox" checked={relayOnly} disabled={busy || isSessionActive}
                            onChange={(event) => { setRelayOnly(event.target.checked); if (event.target.checked) setDirectOnly(false); }} />
                        </label>
                        <label className="vmax-row">
                          <span><strong>Guest controller only</strong><small>No keyboard or mouse</small></span>
                          <input type="checkbox" checked={guestControllerOnly} disabled={busy || isSessionActive}
                            onChange={(event) => setGuestControllerOnly(event.target.checked)} />
                        </label>
                      </>
                    )}
                    {page === "sessions" && (
                      <label className="vmax-row">
                        <span><strong>Direct only, never relay</strong><small>Stops instead of using a relay</small></span>
                        <input type="checkbox" checked={directOnly} disabled={busy || isSessionActive}
                          onChange={(event) => { setDirectOnly(event.target.checked); if (event.target.checked) setRelayOnly(false); }} />
                      </label>
                    )}
                  </div>
                  <div className="vmax-chip-row">
                    <button type="button" className="vmax-secondary" disabled={busy || isSessionActive} onClick={() => { chooseSignalingUrl(DEFAULT_SIGNALING_URL); setRelayOnly(false); }}>Use local Wi-Fi or hotspot</button>
                    {page === "sessions" && mode === "host" && <button type="button" className="vmax-secondary" onClick={() => openSettings("connections")}>Manage relay addresses</button>}
                  </div>
                  {page === "sessions" && mode === "host" && (
                    <>
                      <p className="vmax-section-label">Quality</p>
                      <fieldset disabled={busy || isSessionActive} className="vmax-group">
                        <div className="vmax-row vmax-row-stack">
                          <span><strong>Preset</strong><small>{recommended ? "Dot marks the best fit for this PC" : "Resolution, FPS and bitrate"}</small></span>
                          <div className="vmax-chip-row">
                            <button type="button" className="vmax-secondary" onClick={applyAutomaticConfig}>Auto configure</button>
                            {presets.map((preset) => (
                              <button type="button" className="vmax-secondary" key={preset.id}
                                aria-pressed={preset.id === activePresetId}
                                data-recommended={preset.id === recommended?.id || undefined}
                                title={preset.id === recommended?.id ? `Best for this PC: ${recommended.reason}` : preset.summary}
                                onClick={() => applyPreset(preset.id)}>{preset.name}{preset.id === recommended?.id && <span className="vmax-best-dot" aria-label="Best for this PC" />}</button>
                            ))}
                          </div>
                        </div>
                        <div className="vmax-row">
                          <span><strong><label htmlFor="vmax-dashboard-framerate">Target FPS</label></strong><small>{config.network.protocol === "auto" ? "Constant FPS is always on in Auto" : `Constant FPS is ${config.video.constantFps ? "on" : "off"}`}</small></span>
                          <div className="vmax-chip-row">
                            <select id="vmax-dashboard-framerate" value={config.video.framerate} onChange={(event) => {
                              const fps = STREAM_FRAMERATES.find((candidate) => String(candidate) === event.target.value);
                              if (fps) updateVideo({ framerate: fps });
                            }}>
                              {STREAM_FRAMERATES.map((fps) => <option key={fps} value={fps}>{fps} FPS</option>)}
                            </select>
                            {config.network.protocol !== "auto" && <button type="button" className="vmax-secondary" aria-pressed={config.video.constantFps}
                              onClick={() => updateVideo({ constantFps: !config.video.constantFps })}>
                              Constant FPS
                            </button>}
                          </div>
                        </div>
                        <div className="vmax-row vmax-row-stack">
                          <span className="vmax-inline"><strong><label htmlFor="vmax-dashboard-bitrate">Bitrate</label></strong><span className="tabular-nums">{config.video.bitrateMbps} Mbps</span></span>
                          <input id="vmax-dashboard-bitrate" type="range" min={1} max={MAX_STREAM_BITRATE_MBPS} value={config.video.bitrateMbps} onChange={(event) => updateVideo({ bitrateMbps: Number(event.target.value) })} />
                        </div>
                      </fieldset>
                      <p className="vmax-section-label">Tools</p>
                      <div className="vmax-chip-row">
                        <HostSetup disabled={isSessionActive || busy} />
                        <button type="button" className="vmax-secondary" disabled={busy || isSessionActive} onClick={() => void handleToggleRelay()}>{relayStatus.running ? "Stop local relay" : "Start local relay"}</button>
                      </div>
                    </>
                  )}
                  {relayListNote && joinTab === "discover" && <p className="vmax-status">{relayListNote}</p>}
                </div>
              </details>}
            </section>
          </main>
          )}
          {showsDrawer && drawerOpen && <RoomDrawer voice={voice} stats={voiceStats} onPerson={personMenu} guests={guestsHere} stream={streamNumbers}
            onRole={(slot, role) => void chooseRole(slot, role).catch((error) => setUiError(String(error)))} />}
          </div>
        </div>
      )}
      {qrOpen && <QrScanner onClose={() => setQrOpen(false)} onInvite={(invite) => {
        setQrOpen(false);
        const room = isRoomLink(readInvite(invite));
        if (!room) setInviteInput(invite);
        if (room || (!busy && !isSessionActive)) void handleJoin({ code: invite });
      }} />}
      <SettingsModal
        qos={qos}
        open={settingsOpen}
        initialTab={settingsTab}
        onClose={() => setSettingsOpen(false)}
        config={config}
        onUpdateVideo={updateVideo}
        onUpdateAudio={updateAudio}
        onUpdateNetwork={updateNetwork}
        onUpdateCustomization={updateCustomization}
        onReset={resetConfig}
        presets={presets}
        activePresetId={activePresetId}
        onApplyPreset={applyPreset}
        onSavePreset={savePreset}
        onDeletePreset={deletePreset}
        onAutomaticConfig={applyAutomaticConfig}
        onLongDistanceConfig={applyLongDistanceConfig}
        buildVersion={buildVersion}
        appearancePanel={
          <div className="vmax-form">
            <LookPicker appearance={appearance} onChange={setAppearance} />
            <button type="button" className="vmax-primary" disabled={view === "streaming"} onClick={() => { setSettingsOpen(false); setPage("appearance"); }}>
              <Palette size={16} /> Customize in Appearance Studio
            </button>
          </div>
        }
        updatePanel={
          <UpdatePanel version={buildVersion} state={{
            update,
            checking: updateChecking,
            installing: updateInstalling,
            checkedAt: updateCheckedAt,
            error: updateError,
            automatic: autoUpdate,
            sessionActive: isSessionActive,
            onCheck: () => void checkForUpdate(),
            onAutomatic: (on) => { setAutoUpdate(on); storeFlag("vmax.autoUpdateOff", !on); },
            onInstall: () => void installUpdate(),
            onRestart: restartToUpdate,
          }} />
        }
        accountPanel={
          <AccountPanel
            account={account}
            onAccountChange={refreshAccount}
            profile={friendsState.profile}
            onProfile={friendsState.setProfile}
            avatar={myAvatar}
            onAvatar={handleAvatarChange}
            badge={friendsState.profile?.badge ?? null}
            isAdmin={friendsState.isAdmin}
            onOpenAdmin={() => { setSettingsOpen(false); setPage("admin"); }}
            devices={accountDevices}
            devicesError={accountDevicesError}
            thisDeviceId={thisDevice.current}
            isReady={deviceReady}
            onRefreshDevices={() => void refreshAccountDevices()}
            canHost={canHost}
            alwaysAvailable={alwaysAvailable}
            onAlwaysAvailable={setAlwaysOn}
            network={config.network}
            onUpdateNetwork={updateNetwork}
          />
        }
        voicePanel={<VoiceSettings voice={voice} tools={tools} live={!!voice.room || social.voice.joined} />}
        savedConnections={
          <SavedConnectionsPanel
            saved={saved}
            endpoint={signalingUrl.trim() || DEFAULT_SIGNALING_URL}
            canConnect={!busy && !isSessionActive && view === "lobby"}
            onUpdate={updateSavedConnections}
            onSelect={(endpoint) => {
              chooseSignalingUrl(endpoint);
              setSettingsOpen(false);
            }}
          />
        }
      />
    </>
  );
}

export default App;


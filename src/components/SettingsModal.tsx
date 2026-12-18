import { Fragment, useEffect, useRef, useState, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import {
  ChevronDown,
  CircleUser,
  Eye,
  Gamepad2,
  Monitor,
  Network,
  Palette,
  RotateCcw,
  Server,
  Settings,
  Users,
  Volume2,
  X,
} from "lucide-react";
import type {
  AudioBitrateKbps,
  AudioSettings,
  CustomizationSettings,
  FramePacing,
  GraphicsBackend,
  NetworkSettings,
  NvencSettings,
  ResolutionOption,
  StreamVideoSettings,
  VmaXConfig,
} from "../types";
import { SpeedometerSvg } from "./BitrateGauge";
import { ControllerEditor } from "./ControllerEditor";
import { loadControllerLayout, saveControllerLayout } from "../config/touchController";
import { MAX_STREAM_BITRATE_MBPS, STREAM_FRAMERATES } from "../config/defaults";
import { PERFORMANCE_MODES, performanceModeOf, performanceModePatch, type SettingsPreset } from "../config/presets";

export type SettingsTab = "account" | "general" | "video" | "client" | "audio" | "network" | "relay" | "customization" | "connections" | "controller";

interface RelaySecretsStatus {
  cloudflare_key_id: boolean;
  cloudflare_api_token: boolean;
  custom_relay_secret: boolean;
  turnix_api_token: boolean;
  metered_api_key: boolean;
  usage: { month: string; bytes: number; warn: boolean; over_pause_limit: boolean };
}

interface UacServiceStatus {
  supported: boolean;
  installed: boolean;
  running: boolean;
  helperPresent: boolean;
  processElevated: boolean;
  pipeReachable: boolean;
  secureDesktopActive: boolean;
}

interface SettingsModalProps {
  initialTab: SettingsTab;
  open: boolean;
  onClose: () => void;
  config: VmaXConfig;
  onUpdateVideo: (patch: Partial<StreamVideoSettings>) => void;
  onUpdateAudio: (patch: Partial<AudioSettings>) => void;
  onUpdateNetwork: (patch: Partial<NetworkSettings>) => void;
  onUpdateCustomization: (patch: Partial<CustomizationSettings>) => void;
  onReset: () => void;
  onAutomaticConfig: () => void;
  onLongDistanceConfig: () => void;
  buildVersion: string | null;
  /** Built-in presets followed by the user's own, in display order. */
  presets: readonly SettingsPreset[];
  /** Id of the preset that exactly matches the live configuration, if any. */
  activePresetId: string | null;
  onApplyPreset: (id: string) => void;
  onSavePreset: (name: string) => void;
  onDeletePreset: (id: string) => void;
  savedConnections: ReactNode;
  accountPanel: ReactNode;
  updatePanel: ReactNode;
  /** Quick looks and a way into Appearance Studio. */
  appearancePanel: ReactNode;
}

const NVENC_NUMBER_OPTIONS = [
  { key: "minQp", label: "Minimum QP", hint: "Bounds encoder quality and bitrate on simple content.", min: 0, max: 51 },
  { key: "vbvFrames", label: "VBV buffer in frames", hint: "One frame minimizes rate-control buffering.", min: 1, max: 2 },
  { key: "aqStrength", label: "Adaptive quantization strength", hint: "Shift bits toward detail. Set to 0 to disable.", min: 0, max: 15 },
  { key: "refreshPeriod", label: "Intra refresh period in frames", hint: "Frames between refresh waves at 60 FPS. Faster streams keep the same time between waves.", min: 2, max: 600 },
  { key: "refreshFrames", label: "Intra refresh length in frames", hint: "Frames over which each refresh wave is spread.", min: 1, max: 60 },
] as const;

const CATEGORY_GROUPS: readonly {
  title: string;
  items: readonly { id: SettingsTab; label: string; about: string; icon: typeof Monitor }[];
}[] = [
  { title: "Streaming", items: [
    { id: "video", label: "Video", about: "What this device sends when it hosts.", icon: Monitor },
    { id: "client", label: "Viewer", about: "How this device shows a stream it watches.", icon: Eye },
    { id: "audio", label: "Audio", about: "The sound a host sends.", icon: Volume2 },
    { id: "controller", label: "Controller", about: "Touch buttons and vibration.", icon: Gamepad2 },
  ] },
  { title: "Connection", items: [
    { id: "network", label: "Network", about: "How devices reach each other and recover lost data.", icon: Network },
    { id: "relay", label: "Relays", about: "Your own backup servers for when a direct connection is blocked.", icon: Server },
    { id: "connections", label: "Friends", about: "People and networks you saved.", icon: Users },
  ] },
  { title: "VmaX", items: [
    { id: "general", label: "General", about: "Updates and how VmaX starts.", icon: Settings },
    { id: "customization", label: "Appearance", about: "Pick a look for VmaX.", icon: Palette },
    { id: "account", label: "Account", about: "Sign in to find your own devices.", icon: CircleUser },
  ] },
];

const RESOLUTION_OPTIONS: readonly { value: ResolutionOption; label: string }[] = [
  { value: "native", label: "Native · host display" },
  { value: "720p", label: "720p · HD" },
  { value: "1080p", label: "1080p · FHD" },
  { value: "1440p", label: "1440p · QHD" },
  { value: "4K", label: "4K · UHD" },
];

const AUDIO_BITRATE_OPTIONS: readonly { value: AudioBitrateKbps; label: string }[] = [
  { value: 96, label: "96 kbps" },
  { value: 128, label: "128 kbps" },
  { value: 192, label: "192 kbps" },
  { value: 320, label: "320 kbps" },
];

interface SettingRowProps {
  title: string;
  hint: string;
  children: ReactNode;
}

const FIELD_CLASS =
  "min-w-0 rounded-lg border border-[var(--vmax-control-border)] bg-[var(--vmax-base)] px-2.5 py-2 text-sm text-[var(--vmax-text)] placeholder:text-[var(--vmax-muted)] focus:outline-none focus:border-[var(--vmax-accent)]";
const CARD_CLASS = "rounded-xl border border-[var(--vmax-glass-edge)] bg-[var(--vmax-surface)] p-5";

function SettingGroup({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section aria-label={title}>
      <h4 className="mb-2 text-[13px] font-semibold text-[var(--vmax-text)]">{title}</h4>
      <div className="vmax-list">{children}</div>
    </section>
  );
}

function SettingRow({ title, hint, children }: SettingRowProps) {
  return (
    <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-3 sm:gap-5 px-4 py-3">
      <div className="min-w-0">
        <p className="text-sm font-medium text-[var(--vmax-text)]">{title}</p>
        <p className="text-xs text-[var(--vmax-muted)] mt-0.5">{hint}</p>
      </div>
      <div className="shrink-0">{children}</div>
    </div>
  );
}

interface ToggleSwitchProps {
  checked: boolean;
  onToggle: () => void;
  ariaLabel: string;
  disabled?: boolean;
}

function ToggleSwitch({ checked, onToggle, ariaLabel, disabled }: ToggleSwitchProps) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={ariaLabel}
      disabled={disabled}
      onClick={onToggle}
      className={`relative inline-flex h-8 w-14 sm:h-6 sm:w-11 shrink-0 items-center rounded-full border transition-colors cursor-pointer touch-manipulation disabled:opacity-50 ${
        checked
          ? "border-[var(--vmax-accent)] bg-[var(--vmax-accent)]"
          : "border-[var(--vmax-control-border)] bg-[var(--vmax-base)]"
      }`}
    >
      <span
        className={`inline-block h-6 w-6 sm:h-4 sm:w-4 rounded-full transition-transform ${
          checked
            ? "translate-x-7 sm:translate-x-5.5 bg-[var(--vmax-accent-text)]"
            : "translate-x-1 bg-[var(--vmax-muted)]"
        }`}
      />
    </button>
  );
}

interface SelectControlProps {
  id: string;
  ariaLabel: string;
  value: string;
  onChangeValue: (nextValue: string) => void;
  options: readonly { value: string; label: string }[];
}

function SelectControl({
  id,
  ariaLabel,
  value,
  onChangeValue,
  options,
}: SelectControlProps) {
  return (
    <div className="relative w-full sm:w-auto sm:min-w-[180px]">
      <select
        id={id}
        aria-label={ariaLabel}
        value={value}
        onChange={(e) => onChangeValue(e.target.value)}
        className="w-full min-h-[46px] sm:min-h-0 appearance-none rounded-lg border border-[var(--vmax-control-border)] bg-[var(--vmax-base)] pl-3.5 pr-10 py-2.5 sm:py-2 text-sm sm:text-xs font-medium text-[var(--vmax-text)] focus:outline-none focus:border-[var(--vmax-accent)] transition-colors cursor-pointer touch-manipulation"
      >
        {options.map((opt) => (
          <option key={opt.value} value={opt.value} className="bg-[var(--vmax-surface)] text-[var(--vmax-text)]">
            {opt.label}
          </option>
        ))}
      </select>
      <ChevronDown className="pointer-events-none absolute right-3 top-1/2 -translate-y-1/2 h-4 w-4 sm:h-3.5 sm:w-3.5 text-[var(--vmax-muted)]" />
    </div>
  );
}

interface GraphicsCaps {
  d3d11: boolean;
  d3d12: boolean;
  vulkan: boolean;
  opengl: boolean;
  /** How the viewer draws this run. */
  viewer: string;
  effective: string;
  note: string;
}

/** Select value for CPU encoding; graphics cards are listed by name. */
const CPU_ENCODER = "cpu";
const NVIDIA_VENDOR_ID = 0x10de;

function hasTauriRuntime(): boolean {
  return (
    typeof window !== "undefined" &&
    ("__TAURI_INTERNALS__" in window || "__TAURI__" in window)
  );
}

function NvencControls({ settings, onChange }: { settings: NvencSettings; onChange: (settings: NvencSettings) => void }) {
  return (
    <details>
      <summary className="cursor-pointer px-4 py-3 text-sm font-medium text-[var(--vmax-text)]">NVIDIA NVENC tuning</summary>
      <p className="px-4 pb-2 text-xs text-[var(--vmax-muted)]">Applies when the next hosted stream starts. Supported settings vary by GPU and driver.</p>
      <div className="vmax-setting-rows">
        <SettingRow title="NVENC preset" hint="P4 is the default. P5 sharpens the picture further at the same bitrate; P3 and P2 lower encoder load.">
          <SelectControl id="vmax-nvenc-preset" ariaLabel="NVENC preset" value={String(settings.preset)}
            options={[{ value: "4", label: "P4" }, { value: "5", label: "P5" }, { value: "3", label: "P3" }, { value: "2", label: "P2" }]}
            onChangeValue={(value) => onChange({ ...settings, preset: Number(value) })} />
        </SettingRow>
        <SettingRow title="Encoder rate control" hint="CBR without filler data."><span className="text-xs text-[var(--vmax-muted)]">CBR</span></SettingRow>
        <SettingRow title="Quarter-resolution multipass" hint="Runs a quick low-resolution pass first so bits go where they are needed. Costs some encoder time.">
          <ToggleSwitch ariaLabel="Quarter-resolution multipass" checked={settings.quarterPass}
            onToggle={() => onChange({ ...settings, quarterPass: !settings.quarterPass })} />
        </SettingRow>
        <SettingRow title="Intra refresh" hint="Refresh the picture gradually to help recover from packet loss.">
          <span className="text-xs text-[var(--vmax-muted)]">On supported hardware</span>
        </SettingRow>
        {NVENC_NUMBER_OPTIONS.map(({ key, label, hint, min, max }) => {
          const upper = key === "refreshFrames" ? Math.min(max, settings.refreshPeriod - 1) : max;
          const value = Math.min(upper, settings[key]);
          return (
            <SettingRow key={key} title={label} hint={hint}>
              <label className="flex items-center gap-2 text-xs text-[var(--vmax-text)]">
                <input type="range" aria-label={label} min={min} max={upper} value={value} className="w-24 accent-[var(--vmax-accent)]"
                  onChange={(event) => onChange({ ...settings, [key]: Number(event.target.value) })} />
                <span className="min-w-8 tabular-nums">{value}</span>
              </label>
            </SettingRow>
          );
        })}
      </div>
    </details>
  );
}

export function SettingsModal({
  initialTab,
  open,
  onClose,
  config,
  onUpdateVideo,
  onUpdateAudio,
  onUpdateNetwork,
  onUpdateCustomization,
  onReset,
  presets,
  activePresetId,
  onApplyPreset,
  onSavePreset,
  onDeletePreset,
  onAutomaticConfig,
  onLongDistanceConfig,
  buildVersion,
  savedConnections,
  accountPanel,
  updatePanel,
  appearancePanel,
}: SettingsModalProps) {
  const desktop = !/Android|iPhone|iPad/i.test(navigator.userAgent);
  const [presetName, setPresetName] = useState("");
  const activePreset = presets.find((preset) => preset.id === activePresetId) ?? null;
  const [autostart, setAutostart] = useState(false);
  const [autostartError, setAutostartError] = useState("");
  const isWindows = /Windows/i.test(navigator.userAgent);
  // Windows and Linux hosts share the same audio choices.
  const pcHost = isWindows || (/Linux/i.test(navigator.userAgent) && !/Android/i.test(navigator.userAgent));
  const [runAsAdmin, setRunAsAdmin] = useState(true);
  const [runAsAdminError, setRunAsAdminError] = useState("");
  const [uacStatus, setUacStatus] = useState<UacServiceStatus | null>(null);
  const [uacBusy, setUacBusy] = useState(false);
  const [uacError, setUacError] = useState("");
  const [activeTab, setActiveTab] = useState<SettingsTab>(initialTab);
  const category = CATEGORY_GROUPS.flatMap((group) => group.items).find(({ id }) => id === activeTab)!;
  const [editingLayout, setEditingLayout] = useState(false);
  const contentRef = useRef<HTMLDivElement>(null);
  useEffect(() => { contentRef.current?.scrollTo(0, 0); }, [activeTab]);
  useEffect(() => {
    if (open && desktop) void invoke<boolean>("autostart_enabled").then(setAutostart).catch(() => {});
    if (open && isWindows && hasTauriRuntime()) {
      void invoke<boolean>("run_as_admin_enabled").then(setRunAsAdmin).catch(() => {});
      void invoke<UacServiceStatus>("uac_service_status").then(setUacStatus).catch(() => setUacStatus(null));
    }
  }, [open, desktop, isWindows]);
  async function runUacAction(action: "install" | "start" | "stop" | "uninstall") {
    setUacBusy(true);
    setUacError("");
    try {
      setUacStatus(await invoke<UacServiceStatus>("control_uac_service", { action }));
    } catch (error) {
      setUacError(String(error));
    } finally {
      setUacBusy(false);
    }
  }
  // On a phone the tabs are one scrolling row: keep the chosen one in view.
  useEffect(() => {
    if (!open) return;
    const frame = requestAnimationFrame(() => {
      document.querySelector(".vmax-settings-nav .vmax-active-tab")?.scrollIntoView({ block: "nearest", inline: "nearest" });
    });
    return () => cancelAnimationFrame(frame);
  }, [activeTab, open]);
  const [turnTesting, setTurnTesting] = useState(false);
  const [turnTestResult, setTurnTestResult] = useState<string | null>(null);
  const [relayStatus, setRelayStatus] = useState<RelaySecretsStatus | null>(null);
  const [relayKeyId, setRelayKeyId] = useState("");
  const [relayApiToken, setRelayApiToken] = useState("");
  const [relayCustomSecret, setRelayCustomSecret] = useState("");
  const [relayTurnix, setRelayTurnix] = useState("");
  const [relayMeteredApp, setRelayMeteredApp] = useState("");
  const [relayMeteredKey, setRelayMeteredKey] = useState("");
  const [relayBusy, setRelayBusy] = useState(false);
  const [relayError, setRelayError] = useState<string | null>(null);
  useEffect(() => {
    if (!open || activeTab !== "relay" || !hasTauriRuntime()) return;
    void invoke<RelaySecretsStatus>("relay_secrets_status").then(setRelayStatus).catch(() => {});
  }, [open, activeTab]);
  // Only non-null fields change; "" deletes. Secret values never come back to the UI.
  async function saveRelay(args: {
    cloudflareKeyId?: string | null; cloudflareApiToken?: string | null; customRelaySecret?: string | null;
    turnixApiToken?: string | null; meteredApp?: string | null; meteredApiKey?: string | null;
  }) {
    setRelayBusy(true);
    setRelayError(null);
    try {
      setRelayStatus(await invoke<RelaySecretsStatus>("save_relay_secrets", args));
      return true;
    } catch (error) {
      setRelayError(String(error));
      return false;
    } finally {
      setRelayBusy(false);
    }
  }
  async function testTurn() {
    setTurnTesting(true);
    setTurnTestResult(null);
    try {
      const ms = await invoke<number>("test_turn_relay", {
        server: config.network.turnServer ?? "",
        username: config.network.turnUsername ?? "",
        password: config.network.turnPassword ?? "",
      });
      setTurnTestResult(`TURN allocated a UDP relay in ${ms} ms from this device.`);
    } catch (error) {
      setTurnTestResult(`TURN test failed. ${String(error)}`);
    } finally {
      setTurnTesting(false);
    }
  }
  const [audioOutputs, setAudioOutputs] = useState<{ id: string; name: string }[]>([]);
  const [encoderGpus, setEncoderGpus] = useState<{ name: string; vendor_id: number }[]>([]);
  useEffect(() => {
    if (!open || !hasTauriRuntime()) return;
    void invoke<typeof encoderGpus>("list_encoder_gpus")
      // Two identical cards share a name, and the name is the choice.
      .then((gpus) => setEncoderGpus(gpus.filter((gpu, index) => gpus.findIndex(({ name }) => name === gpu.name) === index)))
      .catch(() => setEncoderGpus([]));
  }, [open]);
  const pickedGpu = encoderGpus.find(({ name }) => name === config.video.encoderGpu);
  const [graphicsCaps, setGraphicsCaps] = useState<GraphicsCaps | null>(null);
  useEffect(() => {
    if (!open || !hasTauriRuntime()) return;
    void invoke<GraphicsCaps>("graphics_backends")
      .then(setGraphicsCaps)
      .catch(() => setGraphicsCaps(null));
  }, [open]);
  useEffect(() => {
    if (!open || activeTab !== "audio" || !pcHost || !hasTauriRuntime()) return;
    void invoke<{ id: string; name: string }[]>("list_host_audio_outputs").then(setAudioOutputs).catch(() => setAudioOutputs([]));
  }, [open, activeTab, pcHost]);
  useEffect(() => { if (open) setActiveTab(initialTab); }, [open, initialTab]);
  const syncTimerRef = useRef<number | null>(null);
  const latestConfigRef = useRef<VmaXConfig>(config);
  latestConfigRef.current = config;
  const { video, audio, network, customization: { statsOverlay } } = config;

  // Sync runtime settings to Rust backend immediately on mount and with short debounce on rapid slider changes.
  useEffect(() => {
    if (!hasTauriRuntime()) {
      return;
    }
    if (syncTimerRef.current !== null) {
      window.clearTimeout(syncTimerRef.current);
    }
    syncTimerRef.current = window.setTimeout(() => {
      syncTimerRef.current = null;
      void invoke("update_settings", { settings: { video, audio, network, customization: { statsOverlay } } }).catch(() => {
        // Backend ignores transient startup/shutdown races cleanly.
      });
    }, 60);
    return () => {
      if (syncTimerRef.current !== null) {
        window.clearTimeout(syncTimerRef.current);
        syncTimerRef.current = null;
      }
    };
  }, [video, audio, network, statsOverlay]);

  const flushAndClose = () => {
    if (syncTimerRef.current !== null) {
      window.clearTimeout(syncTimerRef.current);
      syncTimerRef.current = null;
      if (hasTauriRuntime()) {
        void invoke("update_settings", { settings: latestConfigRef.current }).catch(
          () => {},
        );
      }
    }
    onClose();
  };

  useEffect(() => {
    if (!open) return;
    const handleKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        flushAndClose();
      }
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [open, onClose]);

  if (!open) {
    return null;
  }

  if (editingLayout) {
    return (
      <div className="fixed inset-0 z-50 bg-[var(--vmax-base)]" role="dialog" aria-modal="true" aria-label="Controller studio">
        <ControllerEditor initial={loadControllerLayout()} opacity={config.customization.controllerOpacity} size={config.customization.controllerSize}
          onClose={() => setEditingLayout(false)}
          onSave={(layout) => {
            if (!saveControllerLayout(layout)) return false;
            setEditingLayout(false);
            return true;
          }} />
      </div>
    );
  }

  return (
    <div
      className="vmax-settings-overlay fixed inset-0 z-50 flex items-center justify-center bg-black/55 backdrop-blur-sm p-2.5 sm:p-8"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) {
          flushAndClose();
        }
      }}
      role="dialog"
      aria-modal="true"
      aria-labelledby="vmax-settings-title"
    >
      <div className="vmax-settings-panel w-full max-w-4xl rounded-2xl border border-[var(--vmax-glass-edge)] shadow-2xl shadow-black/45 overflow-hidden flex flex-col h-[min(720px,92dvh)]">
        {/* Modal Header */}
        <div className="vmax-settings-header shrink-0 flex items-center justify-between border-b border-[var(--vmax-glass-edge)] px-4 sm:px-6 py-4 sm:py-5">
          <div className="flex items-center gap-3 min-w-0">
            <div className="flex h-10 w-10 sm:h-9 sm:w-9 shrink-0 items-center justify-center rounded-xl border border-[var(--vmax-glass-edge)] bg-[var(--vmax-card)] text-[var(--vmax-accent)]">
              <Settings className="h-4 w-4" />
            </div>
            <div className="min-w-0">
              <h2
                id="vmax-settings-title"
                className="text-sm font-semibold tracking-wide text-[var(--vmax-text)]"
              >
                VmaX Settings
              </h2>
              {buildVersion && (
                <p className="mt-0.5 text-[11px] leading-tight text-[var(--vmax-muted)]">
                  VmaX {buildVersion}
                </p>
              )}
            </div>
          </div>

          <button
            type="button"
            onClick={flushAndClose}
            aria-label="Close settings"
            className="flex h-11 w-11 sm:h-8 sm:w-8 shrink-0 items-center justify-center rounded-xl sm:rounded-lg border border-[var(--vmax-control-border)] bg-[var(--vmax-card)] text-[var(--vmax-muted)] hover:text-[var(--vmax-text)] transition-colors cursor-pointer touch-manipulation"
          >
            <X className="h-5 w-5 sm:h-4 sm:w-4" />
          </button>
        </div>

        {/* Body: Sidebar + Active Category Panel */}
        <div className="vmax-settings-body flex flex-col md:flex-row flex-1 min-h-0">
          {/* Category Sidebar */}
          <aside className="vmax-settings-nav md:w-56 shrink-0 border-b md:border-b-0 md:border-r border-[var(--vmax-glass-edge)] bg-[var(--vmax-surface)]/70 p-3 sm:p-4">
            <nav
              className="grid grid-cols-2 sm:grid-cols-4 md:grid-cols-1 gap-1.5"
              aria-label="Settings categories"
            >
              {CATEGORY_GROUPS.map((group) => (
                <Fragment key={group.title}>
                  <p className="vmax-settings-nav-title hidden md:block">{group.title}</p>
                  {group.items.map((cat) => {
                    const Icon = cat.icon;
                    const active = activeTab === cat.id;
                    return (
                      <button
                        key={cat.id}
                        type="button"
                        onClick={() => setActiveTab(cat.id)}
                        aria-pressed={active}
                        className={`flex min-w-0 items-center gap-2.5 rounded-lg min-h-[38px] px-3 py-2 text-left transition-colors cursor-pointer touch-manipulation ${
                          active
                            ? "vmax-active-tab"
                            : "text-[var(--vmax-muted)] border border-transparent hover:bg-[var(--vmax-card)] hover:text-[var(--vmax-text)]"
                        }`}
                      >
                        <Icon
                          className={`h-4 w-4 shrink-0 ${active ? "text-[var(--vmax-accent)]" : "text-[var(--vmax-muted)]"}`}
                        />
                        <div className="min-w-0">
                          <p className="text-[13px] font-medium leading-tight">
                            {cat.label}
                          </p>
                        </div>
                      </button>
                    );
                  })}
                </Fragment>
              ))}
            </nav>
          </aside>

          {/* Content Area */}
          <div ref={contentRef} className="vmax-settings-content flex-1 min-w-0 min-h-0 overflow-y-auto overscroll-contain p-4 sm:p-7 space-y-6">
            <header>
              <h3 className="text-base font-semibold text-[var(--vmax-text)]">{category.label}</h3>
              <p className="mt-0.5 text-xs text-[var(--vmax-muted)]">{category.about}</p>
            </header>
            {activeTab === "video" && (
              <>
                <div className="grid gap-3">
                  <section className="vmax-preset-panel" aria-label="Settings presets">
                    <div className="flex flex-wrap items-start justify-between gap-3">
                      <div className="min-w-0">
                        <p className="text-sm font-semibold text-[var(--vmax-text)]">Presets</p>
                        <p className="text-xs text-[var(--vmax-muted)]">
                          One click sets resolution, FPS, bitrate, pacing, FEC, packet window, audio and the overlay together.
                        </p>
                      </div>
                      <div className="flex flex-wrap items-center gap-2">
                        <input
                          aria-label="New preset name"
                          placeholder="Name this setup"
                          value={presetName}
                          maxLength={40}
                          onChange={(event) => setPresetName(event.target.value)}
                          onKeyDown={(event) => {
                            if (event.key !== "Enter") return;
                            event.preventDefault();
                            onSavePreset(presetName);
                            setPresetName("");
                          }}
                          className={FIELD_CLASS}
                        />
                        <button
                          type="button"
                          className="vmax-secondary"
                          onClick={() => {
                            onSavePreset(presetName);
                            setPresetName("");
                          }}
                        >
                          Save current
                        </button>
                      </div>
                    </div>
                    <div className="vmax-chip-row vmax-preset-row mt-3">
                      {presets.map((preset) => (
                        <span
                          key={preset.id}
                          className="vmax-preset-chip"
                        >
                          <button
                            type="button"
                            aria-pressed={preset.id === activePresetId}
                            title={preset.summary}
                            onClick={() => onApplyPreset(preset.id)}
                          >
                            {preset.name}
                          </button>
                          {!preset.builtin && (
                            <button
                              type="button"
                              className="vmax-preset-remove"
                              aria-label={`Delete preset ${preset.name}`}
                              title="Delete this preset"
                              onClick={() => onDeletePreset(preset.id)}
                            >
                              <X className="h-3.5 w-3.5" />
                            </button>
                          )}
                        </span>
                      ))}
                    </div>
                    {activePreset ? (
                      <p className="vmax-status mt-3" role="status">
                        {activePreset.summary}
                      </p>
                    ) : (
                      <p className="vmax-status mt-3" role="status">
                        Custom settings — save them as a preset to come back to them later.
                      </p>
                    )}
                  </section>
                  <section className="vmax-preset-panel" aria-label="Performance mode">
                    <p className="text-sm font-semibold text-[var(--vmax-text)]">Performance mode</p>
                    <p className="text-xs text-[var(--vmax-muted)]">
                      How hard the host GPU works on each frame. No mode lowers the frame rate.
                    </p>
                    <div className="vmax-chip-row vmax-preset-row mt-3">
                      {PERFORMANCE_MODES.map((mode) => (
                        <span key={mode.id} className="vmax-preset-chip">
                          <button
                            type="button"
                            aria-pressed={performanceModeOf(config.video) === mode.id}
                            title={mode.summary}
                            onClick={() => onUpdateVideo(performanceModePatch(config.video, mode.id))}
                          >
                            {mode.label}
                          </button>
                        </span>
                      ))}
                    </div>
                    <p className="vmax-status mt-3" role="status">
                      {PERFORMANCE_MODES.find((mode) => mode.id === performanceModeOf(config.video))?.summary
                        ?? "Custom encoder settings. Pick a mode to reset them."}
                    </p>
                  </section>
                </div>
                <SettingGroup title="Picture">
                  <SettingRow
                    title="Resolution"
                    hint="Target capture and display canvas size"
                  >
                    <SelectControl
                      id="vmax-resolution"
                      ariaLabel="Stream resolution"
                      value={config.video.resolution}
                      options={RESOLUTION_OPTIONS}
                      onChangeValue={(val) => {
                        const match = RESOLUTION_OPTIONS.find((o) => o.value === val);
                        if (match) onUpdateVideo({ resolution: match.value });
                      }}
                    />
                  </SettingRow>
                  <SettingRow
                    title="Lock resolution"
                    hint="Keep the selected frame size within the host display’s limits."
                  >
                    <ToggleSwitch
                      checked={config.video.lockResolution}
                      onToggle={() =>
                        onUpdateVideo({ lockResolution: !config.video.lockResolution })
                      }
                      ariaLabel="Lock stream resolution"
                    />
                  </SettingRow>
                  <SettingRow
                    title="Frame rate"
                    hint="Maximum frames encoded per second"
                  >
                    <SelectControl
                      id="vmax-framerate"
                      ariaLabel="Target framerate"
                      value={String(config.video.framerate)}
                      options={STREAM_FRAMERATES.map((fps) => ({ value: String(fps), label: `${fps} FPS` }))}
                      onChangeValue={(val) => {
                        const fps = STREAM_FRAMERATES.find((candidate) => String(candidate) === val);
                        if (fps) onUpdateVideo({ framerate: fps });
                      }}
                    />
                  </SettingRow>
                  <SettingRow
                    title="Constant FPS"
                    hint={`Keep sending at the selected ${config.video.framerate} FPS, even when the desktop is static.`}
                  >
                    {config.network.protocol === "auto" ? (
                      <span className="text-sm text-[var(--vmax-muted)]">On in Auto</span>
                    ) : (
                      <ToggleSwitch
                        checked={config.video.constantFps}
                        onToggle={() => onUpdateVideo({ constantFps: !config.video.constantFps })}
                        ariaLabel="Constant FPS"
                      />
                    )}
                  </SettingRow>
                  <SettingRow title="Chroma sampling" hint="4:4:4 preserves colored text and one-pixel edges. The next session uses 4:2:0 if either device lacks HEVC 4:4:4 support.">
                    <SelectControl id="vmax-chroma" ariaLabel="Chroma sampling" value={config.video.chroma}
                      options={[
                        { value: "420", label: "4:2:0 · wider compatibility" },
                        { value: "444", label: "4:4:4 · sharper colored text" },
                      ]}
                      onChangeValue={(value) => onUpdateVideo({ chroma: value === "444" ? "444" : "420" })} />
                  </SettingRow>
                  <SettingRow
                    title="Host sharpening"
                    hint="Hardware sharpening on the scaling pass. 0 is off; 40-60 restores detail lost to downscaling."
                  >
                    <div className="flex items-center gap-2 text-xs text-[var(--vmax-text)]">
                      <input
                        type="range"
                        aria-label="Sharpness"
                        min={0}
                        max={100}
                        step={5}
                        value={config.video.sharpness}
                        className="w-24 accent-[var(--vmax-accent)]"
                        onChange={(event) => onUpdateVideo({ sharpness: Number(event.target.value) })}
                      />
                      <span className="min-w-11 tabular-nums">{config.video.sharpness}%</span>
                    </div>
                  </SettingRow>
                </SettingGroup>
                <SettingGroup title="Bitrate">
                  <SettingRow
                    title="Automatic configuration"
                    hint="Auto picks the codec and follows the available bandwidth, without going over your frame rate and resolution."
                  >
                    <div className="flex flex-wrap gap-2">
                      <button type="button" className="vmax-secondary" onClick={onAutomaticConfig}>Auto configure</button>
                      <button type="button" className="vmax-secondary" onClick={onLongDistanceConfig}>Weak or distant connection</button>
                    </div>
                  </SettingRow>
                  <div className="p-4">
                    <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-6">
                      <div className="flex-1 space-y-4">
                        <div className="flex items-center justify-between gap-3">
                          <div>
                            <p className="text-sm font-medium text-[var(--vmax-text)]">{config.video.unlimitedBitrate ? "Fixed bitrate target" : "Adaptive bitrate ceiling"}</p>
                            <p className="text-xs text-[var(--vmax-muted)] mt-0.5">
                              Video bitrate before audio and packet recovery overhead
                            </p>
                          </div>
                          <span className="rounded-lg border border-[var(--vmax-control-border)] bg-[var(--vmax-base)] whitespace-nowrap px-3 py-1 font-mono text-xs font-semibold text-[var(--vmax-text)] tabular-nums">
                            {config.video.bitrateMbps} Mbps
                          </span>
                        </div>

                        <div className="py-1">
                          <input
                            id="vmax-bitrate-slider"
                            type="range"
                            min={1}
                            max={MAX_STREAM_BITRATE_MBPS}
                            step={1}
                            value={config.video.bitrateMbps}
                            aria-label="Target bitrate in Mbps"
                            onChange={(e) =>
                              onUpdateVideo({ bitrateMbps: Number(e.target.value) })
                            }
                            className="w-full h-2.5 sm:h-1.5 rounded-lg bg-[var(--vmax-line)] accent-[var(--vmax-accent)] cursor-pointer touch-manipulation"
                          />
                          <div className="flex justify-between text-[10px] font-mono text-[var(--vmax-muted)] mt-2">
                            <span>1 Mbps</span>
                            <span>100 Mbps</span>
                            <span>{MAX_STREAM_BITRATE_MBPS} Mbps</span>
                          </div>
                        </div>
                      </div>

                      <div className="flex items-center justify-center rounded-xl border border-[var(--vmax-glass-edge)] bg-[var(--vmax-card)] px-4 py-2.5 shrink-0">
                        <SpeedometerSvg
                          bitrateMbps={config.video.bitrateMbps}
                          minMbps={1}
                          maxMbps={MAX_STREAM_BITRATE_MBPS}
                          decimals={0}
                          className="w-36 overflow-visible"
                        />
                      </div>
                    </div>
                  </div>
                  <SettingRow
                    title="Bitrate mode"
                    hint="Fixed never lowers the picture for the connection: if it really can’t carry the bitrate, the stream pauses for a moment to catch up instead of getting blurry. Adaptive lowers the bitrate during a real slowdown and goes straight back after it."
                  >
                    <SelectControl
                      id="vmax-bitrate-mode"
                      ariaLabel="Bitrate mode"
                      value={config.video.unlimitedBitrate ? "fixed" : "adaptive"}
                      options={[
                        { value: "fixed", label: "Fixed · never lower quality" },
                        { value: "adaptive", label: "Adaptive · use available bandwidth" },
                      ]}
                      onChangeValue={(value) => onUpdateVideo({ unlimitedBitrate: value === "fixed" })}
                    />
                  </SettingRow>
                  <SettingRow title="Frame pacing" hint="Choose what the next hosted stream prioritizes as bandwidth falls.">
                    <SelectControl
                      id="vmax-frame-pacing"
                      ariaLabel="Frame pacing"
                      value={config.video.framePacing}
                      options={[
                        { value: "balanced", label: "Balanced" },
                        { value: "motion", label: "Smoother motion" },
                        { value: "detail", label: "Sharper frames" },
                      ]}
                      onChangeValue={(value) => onUpdateVideo({ framePacing: value as FramePacing })}
                    />
                  </SettingRow>
                  <SettingRow title="Host upload speed" hint="Mbps available to the host. Video uses up to 80%.">
                    <input aria-label="Host upload speed in Mbps" type="number" min={1} max={1000} value={config.video.hostUploadMbps}
                      onChange={e => onUpdateVideo({ hostUploadMbps: Math.max(1, Math.min(1000, Math.round(Number(e.target.value)))) })}
                      className={FIELD_CLASS + " w-24 text-right"} />
                  </SettingRow>
                  <SettingRow title="Keep a minimum quality per viewer" hint="Reserves 10 Mbps (HEVC) or 12 Mbps (H.264) for each viewer, so fewer people can join on a slow upload.">
                    <ToggleSwitch ariaLabel="Enforce minimum quality" checked={config.video.strictQuality}
                      onToggle={() => onUpdateVideo({ strictQuality: !config.video.strictQuality })} />
                  </SettingRow>
                </SettingGroup>
                <SettingGroup title="Encoder">
                  <SettingRow title="Preferred codec" hint="The next hosted stream tries this codec first when both devices support it.">
                    <SelectControl id="vmax-stream-codec" ariaLabel="Preferred codec" value={config.video.codec}
                      options={[
                        { value: "auto", label: "Auto" },
                        { value: "h264", label: "H.264" },
                        { value: "hevc", label: "H.265" },
                        { value: "hevc_main10", label: "H.265 Main 10" },
                        { value: "av1", label: "AV1 (hardware only)" },
                      ]}
                      onChangeValue={(value) => onUpdateVideo({ codec: value as StreamVideoSettings["codec"] })} />
                  </SettingRow>
                  <SettingRow
                    title="Encode with"
                    hint="The graphics card that compresses the stream. Automatic picks the fastest one. The CPU is slower."
                  >
                    <SelectControl id="vmax-encoder-gpu" ariaLabel="Encode with"
                      value={video.encoder === "software" ? CPU_ENCODER : video.encoderGpu}
                      options={[
                        { value: "", label: "Automatic" },
                        ...encoderGpus.map(({ name }) => ({ value: name, label: name })),
                        ...(video.encoderGpu && !encoderGpus.some(({ name }) => name === video.encoderGpu)
                          ? [{ value: video.encoderGpu, label: `${video.encoderGpu} · not in this PC` }] : []),
                        { value: CPU_ENCODER, label: "CPU · slower" },
                      ]}
                      onChangeValue={(value) => onUpdateVideo(value === CPU_ENCODER
                        ? { encoder: "software" } : { encoder: "hardware", encoderGpu: value })} />
                  </SettingRow>
                  {config.video.encoder === "hardware" && (!pickedGpu || pickedGpu.vendor_id === NVIDIA_VENDOR_ID) && (
                    <NvencControls settings={config.video.nvenc} onChange={(nvenc) => onUpdateVideo({ nvenc })} />
                  )}
                </SettingGroup>
              </>
            )}
            {activeTab === "client" && (
              <>
                <SettingGroup title="Picture">
                  {isWindows ? (
                    <SettingRow
                      title="Viewer graphics"
                      hint={graphicsCaps
                        ? `Drawing with ${graphicsCaps.viewer} now. ${graphicsCaps.d3d11 ? "" : "Direct3D 11 isn't working on this PC, so Auto uses OpenGL. "}Applies next time you open VmaX.`
                        : "Applies next time you open VmaX."}
                    >
                      <SelectControl
                        id="vmax-viewer-graphics"
                        ariaLabel="Viewer graphics"
                        value={video.renderer === "d3d12" ? "auto" : video.renderer}
                        options={[
                          { value: "auto", label: "Auto" },
                          { value: "d3d11", label: "Direct3D 11" },
                          ...(graphicsCaps?.vulkan === false && video.renderer !== "vulkan"
                            ? [] : [{ value: "vulkan", label: "Vulkan" }]),
                          { value: "opengl", label: "OpenGL · older graphics cards" },
                        ]}
                        onChangeValue={(value) => onUpdateVideo({ renderer: value as GraphicsBackend })} />
                    </SettingRow>
                  ) : (
                    <SettingRow
                      title="Graphics backend"
                      hint={graphicsCaps?.note ?? "Detecting graphics backend…"}
                    >
                      <span className="text-sm text-[var(--vmax-text)]">{graphicsCaps?.effective ?? "—"}</span>
                    </SettingRow>
                  )}
                  <SettingRow title="Viewer sharpening" hint="Sharpens the picture on this device. 0% turns it off.">
                    <div className="flex items-center gap-2 text-xs text-[var(--vmax-text)]">
                      <input type="range" aria-label="Viewer sharpening" min={0} max={100} step={5}
                        value={config.video.viewerSharpness} className="w-24 accent-[var(--vmax-accent)]"
                        onChange={(event) => onUpdateVideo({ viewerSharpness: Number(event.target.value) })} />
                      <span className="min-w-11 tabular-nums">{config.video.viewerSharpness}%</span>
                    </div>
                  </SettingRow>
                  <SettingRow
                    title="Host cursor"
                    hint="The host draws the pointer into the video. Turn it off to use this device's pointer, which moves instantly but only follows your own input."
                  >
                    <ToggleSwitch
                      checked={config.network.hardwareCursor}
                      onToggle={() =>
                        onUpdateNetwork({
                          hardwareCursor: !config.network.hardwareCursor,
                        })
                      }
                      ariaLabel="Toggle hardware cursor"
                    />
                  </SettingRow>
                </SettingGroup>
                <SettingGroup title="On screen">
                  <SettingRow
                    title="Stats overlay"
                    hint="Show FPS, ping, delay and packet loss while streaming. Click it, or press Ctrl+Shift+M, for every detail."
                  >
                    <ToggleSwitch
                      checked={config.customization.statsOverlay}
                      onToggle={() =>
                        onUpdateCustomization({
                          statsOverlay: !config.customization.statsOverlay,
                        })
                      }
                      ariaLabel="Toggle stats overlay"
                    />
                  </SettingRow>
                </SettingGroup>
              </>
            )}
            {activeTab === "audio" && (
              <>
                <SettingGroup title="Sound">
                  <SettingRow title="Stream computer audio" hint="Capture playback in the next hosted session.">
                    <ToggleSwitch
                      checked={config.audio.streamComputerAudio}
                      onToggle={() => onUpdateAudio({ streamComputerAudio: !config.audio.streamComputerAudio })}
                      ariaLabel="Stream computer audio"
                    />
                  </SettingRow>
                  <SettingRow
                    title="Audio bitrate"
                    hint="Opus stereo frame bandwidth"
                  >
                    <SelectControl
                      id="vmax-audio-bitrate"
                      ariaLabel="Audio bitrate"
                      value={String(config.audio.bitrateKbps)}
                      options={AUDIO_BITRATE_OPTIONS.map((o) => ({
                        value: String(o.value),
                        label: o.label,
                      }))}
                      onChangeValue={(val) => {
                        const num = Number(val);
                        const match = AUDIO_BITRATE_OPTIONS.find((o) => o.value === num);
                        if (match) onUpdateAudio({ bitrateKbps: match.value });
                      }}
                    />
                  </SettingRow>
                  <SettingRow
                    title="Noise suppression"
                    hint="Filters background noise out of the audio the host sends."
                  >
                    <ToggleSwitch
                      checked={config.audio.aiNoiseSuppression}
                      onToggle={() =>
                        onUpdateAudio({
                          aiNoiseSuppression: !config.audio.aiNoiseSuppression,
                        })
                      }
                      ariaLabel="Noise suppression"
                    />
                  </SettingRow>
                </SettingGroup>
                {pcHost && (
                  <SettingGroup title="What this PC shares">
                    {pcHost && (
                      <SettingRow title="Exclude Discord audio" hint="Open Discord desktop before hosting. VmaX shares other apps across playback devices.">
                        <ToggleSwitch checked={config.audio.excludeDiscord} ariaLabel="Exclude Discord audio"
                          onToggle={() => onUpdateAudio({ excludeDiscord: !config.audio.excludeDiscord, gameOnly: false })} />
                      </SettingRow>
                    )}
                    {pcHost && !config.audio.excludeDiscord && (
                      <SettingRow title="Game audio only" hint={`Share one ${isWindows ? "Windows " : ""}process and its child processes while keeping Discord private. Applies the next time you host.`}>
                        <ToggleSwitch checked={config.audio.gameOnly} ariaLabel="Game audio only"
                          onToggle={() => onUpdateAudio({ gameOnly: !config.audio.gameOnly })} />
                      </SettingRow>
                    )}
                    {pcHost && config.audio.gameOnly && !config.audio.excludeDiscord && (
                      <SettingRow title="Game process ID" hint={isWindows
                        ? "Open Task Manager → Details and enter the PID of the running game. Update it after restarting the game."
                        : "Open your system monitor, or run pidof with the game's name, and enter the PID of the running game. Update it after restarting the game."}>
                        <input aria-label="Game process ID" type="text" inputMode="numeric" maxLength={10}
                          className={FIELD_CLASS + " w-32"}
                          value={config.audio.gamePid} onChange={(event) => onUpdateAudio({ gamePid: event.target.value.replace(/\D/g, "") })} />
                      </SettingRow>
                    )}
                    {pcHost && !config.audio.gameOnly && !config.audio.excludeDiscord && (
                      <SettingRow title="Host audio output" hint="Shares everything played through this device. Applies the next time you host.">
                        <SelectControl
                          id="vmax-host-audio-output"
                          ariaLabel="Host audio output"
                          value={config.audio.outputDeviceId}
                          options={[
                            { value: "", label: isWindows ? "Windows default playback" : "Default output" },
                            ...(config.audio.outputDeviceId && !audioOutputs.some((device) => device.id === config.audio.outputDeviceId)
                              ? [{ value: config.audio.outputDeviceId, label: "Saved device (unavailable)" }] : []),
                            ...audioOutputs.map((device) => ({ value: device.id, label: device.name })),
                          ]}
                          onChangeValue={(value) => onUpdateAudio({ outputDeviceId: value })}
                        />
                      </SettingRow>
                    )}
                  </SettingGroup>
                )}
              </>
            )}
            {activeTab === "controller" && (
              <>
                <SettingGroup title="Touch controls">
                  <SettingRow title="Button layout" hint="Move, resize, hide or remap the on-screen buttons.">
                    <button type="button" className="vmax-secondary" onClick={() => setEditingLayout(true)}>Edit layout</button>
                  </SettingRow>
                  <SettingRow title="Touch control size" hint="Adjust the size for your grip.">
                    <div className="flex items-center gap-2 text-xs text-[var(--vmax-text)]">
                      <input type="range" aria-label="Touch control size" min={75} max={115} value={config.customization.controllerSize}
                        className="w-24 accent-[var(--vmax-accent)]"
                        onChange={(event) => onUpdateCustomization({ controllerSize: Number(event.target.value) })} />
                      <span className="min-w-10 tabular-nums">{config.customization.controllerSize}%</span>
                    </div>
                  </SettingRow>
                  <SettingRow title="Touch control opacity" hint="Used until you set an opacity in the layout editor.">
                    <div className="flex items-center gap-2 text-xs text-[var(--vmax-text)]">
                      <input type="range" aria-label="Touch control opacity" min={35} max={100} value={config.customization.controllerOpacity}
                        className="w-24 accent-[var(--vmax-accent)]"
                        onChange={(event) => onUpdateCustomization({ controllerOpacity: Number(event.target.value) })} />
                      <span className="min-w-10 tabular-nums">{config.customization.controllerOpacity}%</span>
                    </div>
                  </SettingRow>
                </SettingGroup>
                <SettingGroup title="Vibration">
                  <SettingRow title="Controller haptic feedback" hint="Vibrate supported controllers on host game rumble events.">
                    <ToggleSwitch
                      checked={config.customization.hapticsEnabled}
                      ariaLabel="Controller haptic feedback"
                      onToggle={() => onUpdateCustomization({ hapticsEnabled: !config.customization.hapticsEnabled })}
                    />
                  </SettingRow>
                  <SettingRow title="Vibration intensity" hint="Strength of controller vibration motors.">
                    <div className="flex items-center gap-2 text-xs text-[var(--vmax-text)]">
                      <input type="range" aria-label="Vibration intensity" min={0} max={100} value={config.customization.hapticsIntensity}
                        disabled={!config.customization.hapticsEnabled} className="w-24 accent-[var(--vmax-accent)]"
                        onChange={(event) => onUpdateCustomization({ hapticsIntensity: Number(event.target.value) })} />
                      <span className="min-w-10 tabular-nums">{config.customization.hapticsIntensity}%</span>
                    </div>
                  </SettingRow>
                </SettingGroup>
              </>
            )}
            {activeTab === "network" && (
              <>
                <SettingGroup title="Connection">
                  <SettingRow
                    title="Protocol"
                    hint="Auto uses Raw UDP when a direct probe succeeds and WebRTC otherwise."
                  >
                    <SelectControl
                      id="vmax-transport"
                      ariaLabel="Transport protocol"
                      value={config.network.protocol}
                      options={[
                        { value: "auto", label: "Auto" },
                        { value: "quic", label: "Legacy QUIC" },
                        { value: "raw_udp", label: "Legacy Raw UDP" },
                      ]}
                      onChangeValue={(protocol) => {
                        if (protocol === "auto" || protocol === "quic" || protocol === "raw_udp")
                          onUpdateNetwork({ protocol });
                      }}
                    />
                  </SettingRow>
                  <SettingRow
                    title="Relays for blocked connections"
                    hint={(config.network.turnServer ?? "").trim()
                      ? `TURN server configured (${config.network.turnServer?.trim()}).`
                      : "Optional fallback relays when direct peer-to-peer is blocked."}
                  >
                    <button type="button" className="vmax-secondary" onClick={() => setActiveTab("relay")}>
                      Manage relays
                    </button>
                  </SettingRow>
                </SettingGroup>
                <SettingGroup title="Weak connections">
                  <div className="space-y-4 p-4">
                    <div className="flex items-center justify-between gap-3">
                      <div className="flex items-start gap-3">
                        <div>
                          <p className="text-sm font-medium text-[var(--vmax-text)]">
                            Forward Error Correction (FEC)
                          </p>
                          <p className="text-xs text-[var(--vmax-muted)] mt-0.5">
                            Starting parity budget. Enabled QUIC sessions adapt it to packet loss.
                          </p>
                        </div>
                      </div>
                      <span className="rounded-lg border border-[var(--vmax-control-border)] bg-[var(--vmax-base)] px-3 py-1 font-mono text-xs font-semibold text-[var(--vmax-text)] tabular-nums">
                        {config.network.fecRedundancyPct}%
                      </span>
                    </div>

                    <div className="py-1">
                      <input
                        id="vmax-fec-slider"
                        type="range"
                        min={0}
                        max={20}
                        step={1}
                        value={config.network.fecRedundancyPct}
                        aria-label="Forward Error Correction redundancy percentage"
                        onChange={(e) =>
                          onUpdateNetwork({
                            fecRedundancyPct: Number(e.target.value),
                          })
                        }
                        className="w-full h-2.5 sm:h-1.5 rounded-lg bg-[var(--vmax-line)] accent-[var(--vmax-accent)] cursor-pointer touch-manipulation"
                      />
                      <div className="flex justify-between text-[10px] font-mono text-[var(--vmax-muted)] mt-2">
                        <span>0% &middot; off</span>
                        <span>10%</span>
                        <span>20%</span>
                      </div>
                    </div>
                  </div>
                  <SettingRow title="Packet recovery window" hint="Allow extra time for late packets and short send bursts on the next connection. Complete frames play immediately.">
                    <div className="flex items-center gap-2 text-xs text-[var(--vmax-text)]">
                      <input type="range" aria-label="Packet recovery window" min={8} max={80} step={1}
                        value={config.network.packetWindowMs} className="w-24 accent-[var(--vmax-accent)]"
                        onChange={(event) => onUpdateNetwork({ packetWindowMs: Number(event.target.value) })} />
                      <span className="min-w-11 tabular-nums">{config.network.packetWindowMs} ms</span>
                    </div>
                  </SettingRow>
                </SettingGroup>
              </>
            )}
            {activeTab === "relay" && (
              <>
                <div className="space-y-3.5">
                  <section className="vmax-preset-panel" aria-label="Host relay">
                    <p className="text-sm font-semibold text-[var(--vmax-text)]">Host relay (your own free accounts)</p>
                    <p className="text-xs text-[var(--vmax-muted)]">
                      Direct P2P is always tried first. A relay is used only when direct fails. Guests need no setup.
                    </p>
                  </section>

                  <section className="vmax-preset-panel" aria-label="Free relays, no card">
                    <p className="text-sm font-semibold text-[var(--vmax-text)]">Free relays (no card needed)</p>
                    <p className="text-xs text-[var(--vmax-muted)]">Add one or more. VmaX tries them in order and uses the first that answers.</p>

                    <p className="mt-3 text-xs font-semibold text-[var(--vmax-text)]">1. ExpressTURN / generic TURN server (1,000 GB/month free)</p>
                    <ol className="mt-1 list-decimal space-y-1 pl-5 text-xs text-[var(--vmax-muted)]">
                      <li>Sign up for the free plan.{" "}
                        <button type="button" onClick={() => void openUrl("https://expressturn.com/").catch(() => {})} className="text-[var(--vmax-accent)] underline underline-offset-2 hover:opacity-80">Open ExpressTURN</button>
                      </li>
                      <li>Copy the server address, username and password into these three boxes. They save as you type.</li>
                    </ol>
                    <div className="mt-2 grid gap-2 sm:grid-cols-3">
                      <input className={FIELD_CLASS} aria-label="TURN server" placeholder="server.expressturn.com:3478" autoCapitalize="none" spellCheck={false}
                        value={config.network.turnServer ?? ""} onChange={(event) => onUpdateNetwork({ turnServer: event.target.value })} />
                      <input className={FIELD_CLASS} aria-label="TURN username" placeholder="Username" autoCapitalize="none" spellCheck={false} autoComplete="off"
                        value={config.network.turnUsername ?? ""} onChange={(event) => onUpdateNetwork({ turnUsername: event.target.value })} />
                      <input className={FIELD_CLASS} aria-label="TURN password" type="password" placeholder="Password" autoComplete="off"
                        value={config.network.turnPassword ?? ""} onChange={(event) => onUpdateNetwork({ turnPassword: event.target.value })} />
                    </div>
                    <div className="mt-3 flex flex-wrap items-center gap-3">
                      <button type="button" onClick={testTurn} disabled={turnTesting || !(config.network.turnServer ?? "").trim()}
                        className="vmax-secondary">
                        {turnTesting ? "Testing…" : "Test TURN"}
                      </button>
                      {turnTestResult && <p role="status" className="text-xs text-[var(--vmax-muted)]">{turnTestResult}</p>}
                    </div>

                    <p className="mt-4 text-xs font-semibold text-[var(--vmax-text)]">2. Turnix: 10 GB/month free</p>
                    <ol className="mt-1 list-decimal space-y-1 pl-5 text-xs text-[var(--vmax-muted)]">
                      <li>Sign up for the free plan and create an API token.{" "}
                        <button type="button" onClick={() => void openUrl("https://turnix.io/").catch(() => {})} className="text-[var(--vmax-accent)] underline underline-offset-2 hover:opacity-80">Open Turnix</button>
                      </li>
                      <li>Paste the token and press Save.</li>
                    </ol>
                    <div className="mt-2 flex flex-wrap items-center gap-2">
                      <input className={FIELD_CLASS} aria-label="Turnix API token" type="password" autoComplete="off" spellCheck={false}
                        placeholder={relayStatus?.turnix_api_token ? "Saved" : "API token"}
                        value={relayTurnix} onChange={(event) => setRelayTurnix(event.target.value)} />
                      <button type="button" disabled={relayBusy || !relayTurnix.trim()} className="vmax-secondary"
                        onClick={async () => { if (await saveRelay({ turnixApiToken: relayTurnix.trim() })) setRelayTurnix(""); }}>Save</button>
                      {relayStatus?.turnix_api_token && (
                        <button type="button" disabled={relayBusy} className="vmax-secondary vmax-danger-button"
                          onClick={() => void saveRelay({ turnixApiToken: "" })}>Remove</button>
                      )}
                    </div>

                    <p className="mt-4 text-xs font-semibold text-[var(--vmax-text)]">3. Metered: small free tier</p>
                    <ol className="mt-1 list-decimal space-y-1 pl-5 text-xs text-[var(--vmax-muted)]">
                      <li>Sign up for free and create a TURN app.{" "}
                        <button type="button" onClick={() => void openUrl("https://dashboard.metered.ca/signup").catch(() => {})} className="text-[var(--vmax-accent)] underline underline-offset-2 hover:opacity-80">Open Metered</button>
                      </li>
                      <li>Paste the app name (the part before .metered.live) and the API key, then press Save.</li>
                    </ol>
                    <div className="mt-2 grid gap-2 sm:grid-cols-[1fr_1fr_auto_auto]">
                      <input className={FIELD_CLASS} aria-label="Metered app name" placeholder={relayStatus?.metered_api_key ? "Saved" : "App name"} autoCapitalize="none" spellCheck={false}
                        value={relayMeteredApp} onChange={(event) => setRelayMeteredApp(event.target.value)} />
                      <input className={FIELD_CLASS} aria-label="Metered API key" type="password" autoComplete="off" spellCheck={false}
                        placeholder={relayStatus?.metered_api_key ? "Saved" : "API key"}
                        value={relayMeteredKey} onChange={(event) => setRelayMeteredKey(event.target.value)} />
                      <button type="button" disabled={relayBusy || !relayMeteredApp.trim() || !relayMeteredKey.trim()} className="vmax-secondary"
                        onClick={async () => {
                          if (await saveRelay({ meteredApp: relayMeteredApp.trim(), meteredApiKey: relayMeteredKey.trim() })) {
                            setRelayMeteredApp("");
                            setRelayMeteredKey("");
                          }
                        }}>Save</button>
                      {relayStatus?.metered_api_key && (
                        <button type="button" disabled={relayBusy} className="vmax-secondary vmax-danger-button"
                          onClick={() => void saveRelay({ meteredApp: "", meteredApiKey: "" })}>Remove</button>
                      )}
                    </div>
                  </section>

                  <section className="vmax-preset-panel" aria-label="Cloudflare Realtime TURN">
                    <p className="text-sm font-semibold text-[var(--vmax-text)]">Cloudflare Realtime TURN</p>
                    <p className="text-xs text-[var(--vmax-warm)]">Optional. Cloudflare asks for a card on file before it turns TURN on, even though the first 1,000 GB each month are free.</p>
                    <ol className="mt-2 list-decimal space-y-1 pl-5 text-xs text-[var(--vmax-muted)]">
                      <li>
                        Open the Cloudflare dashboard, go to Realtime, then TURN Server, and create a TURN key (free up to 1,000 GB per month).{" "}
                        <button type="button" onClick={() => void openUrl("https://dash.cloudflare.com/?to=/:account/calls").catch(() => {})}
                          className="text-[var(--vmax-accent)] underline underline-offset-2 hover:opacity-80">Open dashboard</button>
                      </li>
                      <li>Copy the Turn Token ID and API Token.</li>
                      <li>Paste them below and press Save.</li>
                    </ol>
                    <div className="mt-3 grid gap-2 sm:grid-cols-2">
                      <input className={FIELD_CLASS} aria-label="Cloudflare Turn Token ID" type="password" autoComplete="off" spellCheck={false}
                        placeholder={relayStatus?.cloudflare_key_id ? "Saved" : "Turn Token ID"}
                        value={relayKeyId} onChange={(event) => setRelayKeyId(event.target.value)} />
                      <input className={FIELD_CLASS} aria-label="Cloudflare API token" type="password" autoComplete="off" spellCheck={false}
                        placeholder={relayStatus?.cloudflare_api_token ? "Saved" : "API Token"}
                        value={relayApiToken} onChange={(event) => setRelayApiToken(event.target.value)} />
                    </div>
                    <div className="mt-3 flex flex-wrap items-center gap-3">
                      <button type="button" disabled={relayBusy}
                        onClick={async () => {
                          if (await saveRelay({ cloudflareKeyId: relayKeyId.trim() || null, cloudflareApiToken: relayApiToken.trim() || null })) {
                            setRelayKeyId("");
                            setRelayApiToken("");
                          }
                        }}
                        className="vmax-secondary">
                        Save
                      </button>
                      {(relayStatus?.cloudflare_key_id || relayStatus?.cloudflare_api_token) && (
                        <button type="button" disabled={relayBusy}
                          onClick={async () => {
                            if (await saveRelay({ cloudflareKeyId: "", cloudflareApiToken: "" })) {
                              setRelayKeyId("");
                              setRelayApiToken("");
                            }
                          }}
                          className="vmax-secondary vmax-danger-button">
                          Remove
                        </button>
                      )}
                    </div>
                  </section>

                  <section className="vmax-preset-panel" aria-label="Relay usage">
                    <div className="flex flex-wrap items-center justify-between gap-3">
                      <div>
                        <p className="text-sm font-semibold text-[var(--vmax-text)]">Usage</p>
                        {relayStatus ? (
                          <p role="status" className={`mt-1 text-xs ${relayStatus.usage.over_pause_limit ? "text-[var(--vmax-danger)]" : relayStatus.usage.warn ? "text-[var(--vmax-warm)]" : "text-[var(--vmax-muted)]"}`}>
                            This month ({relayStatus.usage.month}): {(relayStatus.usage.bytes / 1e9).toFixed(1)} GB of 1,000 GB free
                          </p>
                        ) : (
                          <p className="mt-1 text-xs text-[var(--vmax-muted)]">Usage unavailable.</p>
                        )}
                      </div>
                      <label className="flex items-center gap-2 text-xs text-[var(--vmax-text)]">
                        <ToggleSwitch
                          checked={config.network.pauseCloudflareAtLimit}
                          ariaLabel="Pause Cloudflare relay at 900 GB this month"
                          onToggle={() => onUpdateNetwork({ pauseCloudflareAtLimit: !config.network.pauseCloudflareAtLimit })}
                        />
                        <span>Pause Cloudflare relay at 900 GB</span>
                      </label>
                    </div>
                  </section>

                  <section className="vmax-preset-panel" aria-label="Self-hosted relay">
                    <p className="text-sm font-semibold text-[var(--vmax-text)]">Self-hosted relay</p>
                    <div className="mt-3 grid gap-2 sm:grid-cols-2">
                      <input className={FIELD_CLASS} aria-label="Self-hosted relay address" placeholder="relay.example.com:3479" autoCapitalize="none" spellCheck={false}
                        value={config.network.customRelayUrl} onChange={(event) => onUpdateNetwork({ customRelayUrl: event.target.value })} />
                      <input className={FIELD_CLASS} aria-label="Self-hosted relay secret" type="password" autoComplete="off" spellCheck={false}
                        placeholder={relayStatus?.custom_relay_secret ? "Saved" : "Shared secret (16+ characters)"}
                        value={relayCustomSecret} onChange={(event) => setRelayCustomSecret(event.target.value)} />
                    </div>
                    <div className="mt-3 flex flex-wrap items-center gap-3">
                      <button type="button" disabled={relayBusy}
                        onClick={async () => {
                          const secret = relayCustomSecret.trim();
                          if (secret && secret.length < 16) {
                            setRelayError("Shared secret must be at least 16 characters.");
                            return;
                          }
                          if (await saveRelay({ customRelaySecret: secret || null })) setRelayCustomSecret("");
                        }}
                        className="vmax-secondary">
                        Save
                      </button>
                      {relayStatus?.custom_relay_secret && (
                        <button type="button" disabled={relayBusy}
                          onClick={async () => {
                            if (await saveRelay({ customRelaySecret: "" })) setRelayCustomSecret("");
                          }}
                          className="vmax-secondary vmax-danger-button">
                          Remove
                        </button>
                      )}
                    </div>
                    <p className="mt-2 text-xs text-[var(--vmax-muted)]">Run vmax-relay udp --secret TOKEN on any free VPS. See deploy/udp-relay/README.md.</p>
                  </section>

                  {relayError && <p role="alert" className="vmax-error text-xs">{relayError}</p>}
                </div>
              </>
            )}
            {activeTab === "connections" && savedConnections}
            {activeTab === "general" && (
              <>
                {updatePanel}
                {desktop && (
                  <>
                    <SettingGroup title="Startup">
                      <SettingRow
                        title="Start minimized to tray on boot"
                        hint={autostartError ? autostartError : "Keep VmaX available from the desktop tray."}
                      >
                        <ToggleSwitch
                          checked={autostart}
                          ariaLabel="Start minimized to tray on boot"
                          onToggle={() => {
                            const enabled = !autostart;
                            setAutostartError("");
                            void invoke("set_autostart", { enabled })
                              .then(() => setAutostart(enabled))
                              .catch((error) => setAutostartError(String(error)));
                          }}
                        />
                      </SettingRow>
                      {isWindows && (
                        <SettingRow
                          title="Run as administrator"
                          hint={runAsAdminError ? runAsAdminError : "Lets people you host control Task Manager and other administrator apps. Windows asks each time VmaX starts. Applies next time you open VmaX."}
                        >
                          <ToggleSwitch
                            checked={runAsAdmin}
                            ariaLabel="Run as administrator"
                            onToggle={() => {
                              const enabled = !runAsAdmin;
                              setRunAsAdminError("");
                              void invoke("set_run_as_admin", { enabled })
                                .then(() => setRunAsAdmin(enabled))
                                .catch((error) => setRunAsAdminError(String(error)));
                            }}
                          />
                        </SettingRow>
                      )}
                    </SettingGroup>
                    {isWindows && (
                      <section className={CARD_CLASS + " space-y-3"} aria-label="UAC & lock-screen control">
                        <div className="flex flex-wrap items-center justify-between gap-2">
                          <div>
                            <p className="text-sm font-semibold text-[var(--vmax-text)]">UAC &amp; lock-screen control (service)</p>
                            <p className="text-xs text-[var(--vmax-muted)] mt-0.5">
                              Optional Windows background service that keeps video and clicks working on User Account Control prompts and the lock screen.
                            </p>
                          </div>
                          <span className={`vmax-chip ${uacStatus?.running ? "vmax-chip-accent" : ""}`}>
                            {uacStatus?.running
                              ? "Running"
                              : uacStatus?.installed
                                ? "Stopped"
                                : "Not installed"}
                          </span>
                        </div>
                        <div className="vmax-warning-box">
                          <strong>Security warning:</strong> This service runs with full system rights. Anyone you let control your PC — including a friend with <em>Skip approval</em> enabled — could click <strong>Yes</strong> on Windows admin prompts.
                        </div>
                        {uacStatus?.installed && uacStatus.running && !uacStatus.processElevated && (
                          <p className="text-xs text-[var(--vmax-warm)]" role="status">
                            Run as administrator is off, so VmaX cannot connect to VmaXService for UAC or lock-screen prompts. Turn Run as administrator back on and restart VmaX.
                          </p>
                        )}
                        {!uacStatus?.installed && uacStatus && !uacStatus.helperPresent && (
                          <p className="text-xs text-[var(--vmax-muted)]">
                            Install via <code>VmaX-Setup.exe</code> (or place <code>VmaXService.exe</code> next to <code>VmaX.exe</code>) to enable this switch.
                          </p>
                        )}
                        {uacError && <p className="vmax-error text-xs" role="alert">{uacError}</p>}
                        <div className="flex flex-wrap gap-2">
                          {!uacStatus?.installed ? (
                            <button
                              type="button"
                              className="vmax-secondary"
                              disabled={uacBusy || !uacStatus?.helperPresent}
                              onClick={() => void runUacAction("install")}
                            >
                              {uacBusy ? "Installing…" : "Install service (Admin)"}
                            </button>
                          ) : (
                            <>
                              <button
                                type="button"
                                className="vmax-secondary"
                                disabled={uacBusy}
                                onClick={() => void runUacAction(uacStatus.running ? "stop" : "start")}
                              >
                                {uacBusy ? "Working…" : uacStatus.running ? "Stop service" : "Start service"}
                              </button>
                              <button
                                type="button"
                                className="vmax-secondary vmax-danger-button"
                                disabled={uacBusy}
                                onClick={() => void runUacAction("uninstall")}
                              >
                                Uninstall service
                              </button>
                            </>
                          )}
                        </div>
                      </section>
                    )}
                  </>
                )}
              </>
            )}
            {activeTab === "customization" && appearancePanel}
            {activeTab === "account" && accountPanel}
          </div>
        </div>

        {/* Footer */}
        <div className="vmax-settings-footer shrink-0 flex items-center justify-between gap-3 border-t border-[var(--vmax-glass-edge)] bg-[var(--vmax-surface)]/80 px-4 sm:px-6 py-4 pb-[max(1rem,env(safe-area-inset-bottom))]">
          <button
            type="button"
            onClick={onReset}
            className="vmax-secondary vmax-danger-button"
          >
            <RotateCcw className="h-4 w-4 sm:h-3.5 sm:w-3.5" />
            <span>Reset all settings</span>
          </button>

          <button
            type="button"
            onClick={flushAndClose}
            className="vmax-primary"
          >
            Done
          </button>
        </div>
      </div>
    </div>
  );
}

import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { Check, ChevronDown, Copy, Download, Gamepad2, Globe, Keyboard, MonitorCog, MousePointer2, Square, UserX, Wifi } from "lucide-react";
import { getVersion } from "@tauri-apps/api/app";
import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import { QRCodeSVG } from "qrcode.react";
import { connectionPathLabel, connectionPathWhy, type ConnectionPhase, type HardwareTelemetry, type NetworkTelemetry, type PacketLogEntry, type VmaXConfig } from "../types";
import { sameGuestName, type Friend } from "../lib/friends";
import { webInvite } from "../lib/inviteLink";
import { diagnose } from "../lib/streamHealth";
import { buildHostReport } from "../lib/diagnostics";
import type { Social } from "../lib/useSocial";
import type { GameOverlayControl } from "../lib/gameOverlay";
import type { StreamTools } from "../lib/useStreamTools";
import type { VoiceRoom } from "../lib/useVoiceRoom";
import { DiagnosticsButtons } from "./DiagnosticsButtons";
import { HardwareStats } from "./HardwareStats";
import { OneTimeInvite } from "./OneTimeInvite";
import { PingGraph } from "./PingGraph";
import { SocialPanel } from "./SocialPanel";
import { UserAvatar } from "./UserAvatar";
import { VipCrown } from "./VipCrown";

// The free, signed installer for the virtual Xbox controller driver guests play through.
const CONTROLLER_DRIVER_URL = "https://github.com/nefarius/ViGEmBus/releases/latest";

interface HostingDashboardProps {
  /** What becomes of marking packets; null while it is off. */
  qos: string | null;
  telemetry: NetworkTelemetry;
  hardware: HardwareTelemetry;
  pingSamples: number[];
  config: VmaXConfig;
  logs: PacketLogEntry[];
  busy: boolean;
  onStopHosting: () => void;
  hostOnlyInput: boolean;
  onToggleHostOnly: () => Promise<void>;
  /** This host can't take input from guests at all (a Chromebook). */
  watchOnly?: boolean;
  /** New guests start with a controller and nothing else. */
  guestControllerOnly: boolean;
  /** One person at a time on the keyboard and mouse. */
  exclusiveInput: boolean;
  onExclusiveInput: (enabled: boolean) => Promise<void>;
  /** Null where the screen can not be hidden. */
  privacy: { hide: boolean; lock: boolean } | null;
  onPrivacy: (next: { hide: boolean; lock: boolean }) => Promise<void>;
  social: Social;
  gameOverlay: GameOverlayControl;
  tools: StreamTools;
  /** Limits set for one guest, by player slot (missing = what every guest starts with). */
  slotPermissions: Record<number, GuestPermissions>;
  onSlotPermissions: (slot: number, permissions: GuestPermissions) => Promise<void>;
  /** New guests only watch. */
  watchFirst: boolean;
  /** Gives one guest control, or lets it only watch. */
  onControl: (slot: number, allow: boolean) => Promise<void>;
  voice: VoiceRoom;
  /** Guests that may change which screen everyone sees. */
  screenSlots: Record<number, boolean>;
  onScreenSlot: (slot: number, allowed: boolean) => Promise<void>;
  onRemoveGuest: (slot: number) => Promise<void>;
  /** Guests recognised as friends, by slot. */
  friends?: Friend[];
  resolutionLabel: string;
}

export interface GuestPermissions {
  keyboard: boolean;
  mouse: boolean;
  controller: boolean;
}

const PHASE_LABEL: Record<ConnectionPhase, string> = {
  idle: "Starting",
  discovering_nat: "Starting",
  waiting_for_peer: "Waiting for a viewer",
  hole_punching: "Connecting",
  quic_handshake: "Connecting",
  connected: "Live",
  disconnected: "Ended",
  failed: "Couldn’t connect",
};

const ALL_INPUT: GuestPermissions = { keyboard: true, mouse: true, controller: true };
const CONTROLLER_ONLY: GuestPermissions = { keyboard: false, mouse: false, controller: true };
const NO_INPUT: GuestPermissions = { keyboard: false, mouse: false, controller: false };
const INPUTS = [
  ["controller", "Controller", Gamepad2],
  ["keyboard", "Keyboard", Keyboard],
  ["mouse", "Mouse", MousePointer2],
] as const;

export function HostingDashboard({ telemetry, qos, hardware, pingSamples, config, logs, busy, onStopHosting, hostOnlyInput, onToggleHostOnly, watchOnly, guestControllerOnly, exclusiveInput, onExclusiveInput, privacy, onPrivacy, gameOverlay, tools, social, slotPermissions, onSlotPermissions, watchFirst, onControl, voice, screenSlots, onScreenSlot, onRemoveGuest, friends, resolutionLabel }: HostingDashboardProps) {
  const [copyState, setCopyState] = useState<"link" | "code" | "failed" | null>(null);
  useEffect(() => {
    if (copyState === null || copyState === "failed") return;
    const timer = window.setTimeout(() => setCopyState(null), 2_000);
    return () => window.clearTimeout(timer);
  }, [copyState]);
  const connected = telemetry.phase === "connected";
  const [inputError, setInputError] = useState("");
  /** Whose turn it is on the keyboard and mouse; null is the host or nobody. */
  const [turn, setTurn] = useState<number | null>(null);
  useEffect(() => {
    const subscription = listen<number | null>("vmax://input-turn", ({ payload }) => setTurn(payload));
    return () => { void subscription.then((stop) => stop()); };
  }, []);
  const [removing, setRemoving] = useState<number | null>(null);
  const auto = telemetry.invite_uri?.startsWith("vmax://join/auto?") ?? false;
  const invite = telemetry.phase === "waiting_for_peer" || (auto && connected)
    ? telemetry.invite_uri : null;
  const internet = auto || new URLSearchParams(invite?.split("?")[1]).get("sig")?.startsWith("wss://");

  async function copy(value: string, kind: "link" | "code") {
    try {
      await navigator.clipboard.writeText(value);
      setCopyState(kind);
    } catch {
      setCopyState("failed");
    }
  }

  const steps = pingSamples.slice(1).map((ping, index) => Math.abs(ping - pingSamples[index]));
  // Frames that go missing are counted on the viewer; here only the link and the encoder are known.
  const health = diagnose({
    captureFps: null, receivedFps: hardware.fps, usualFps: null, drawnFps: null, lostFrames: 0,
    lossPct: telemetry.packet_loss_pct,
    pingMs: telemetry.rtt_ms,
    jitterMs: steps.length ? steps.reduce((sum, step) => sum + step, 0) / steps.length : 0,
    encodeMs: hardware.encodeLatencyMs,
    relayed: telemetry.relayed,
  });

  async function hostReport() {
    const [version, natType] = await Promise.all([getVersion().catch(() => null), invoke<string>("nat_type").catch(() => null)]);
    return buildHostReport({
      version, natType, qos,
      pipeline: hardware.pipelineLabel, encodeMs: hardware.encodeLatencyMs, fps: hardware.fps,
      targetMbps: telemetry.target_bitrate_bps / 1_000_000,
      path: connectionPathLabel(telemetry.connection_path, telemetry.relayed),
      rttMs: connected ? telemetry.rtt_ms : null,
      lossPct: telemetry.packet_loss_pct,
      guestsMs: (telemetry.guests ?? []).map((guest) => guest.rtt_ms),
      events: logs.map((entry) => `${new Date(entry.ts_ms).toLocaleTimeString()}  ${entry.channel}  ${entry.summary}`),
    });
  }

  const guests = telemetry.guests ?? [];
  const startWith = watchFirst ? NO_INPUT : guestControllerOnly ? CONTROLLER_ONLY : ALL_INPUT;
  const playerCount = auto ? telemetry.active_players ?? guests.length : connected ? 1 : 0;
  const bitrate = (connected ? telemetry.target_bitrate_bps / 1_000_000 : config.video.bitrateMbps).toFixed(1);

  return (
    <main className="vmax-lobby vmax-workspace-content">
      <section className="vmax-panel vmax-host-panel">
        <header className="vmax-page-head">
          <div>
            <p className="vmax-kicker"><span className="vmax-live-dot" data-live={connected} aria-hidden="true" />{connected ? "Live" : PHASE_LABEL[telemetry.phase]}</p>
            <h1>Hosting</h1>
            <p role="status">{resolutionLabel} · {config.video.framerate} FPS · {playerCount}/{auto ? 4 : 1} {auto ? "players" : "viewer"}</p>
          </div>
          <div className="vmax-chip-row">
            <button type="button" className="vmax-secondary vmax-danger-button" disabled={busy} onClick={onStopHosting}><Square size={15} /> Stop hosting</button>
          </div>
        </header>

        {telemetry.last_error && <p className="vmax-error" role="alert">{telemetry.last_error}</p>}
        {inputError && <p className="vmax-error" role="alert">{inputError}</p>}

        {invite && (
          <section className="vmax-glass-card vmax-invite">
            <div className="vmax-qr"><QRCodeSVG value={webInvite(invite)} size={124} level="M" /></div>
            <div className="vmax-form">
              <p className="vmax-section-label">{internet ? <Globe size={14} /> : <Wifi size={14} />} {internet ? "Invite" : "Invite · this network only"}</p>
              {auto && <p className="vmax-status">The link joins at once. The code asks you first.</p>}
              <input id="vmax-share-link" aria-label="Invite link" readOnly value={webInvite(invite)} onFocus={(event) => event.currentTarget.select()} />
              <div className="vmax-chip-row">
                <button type="button" className="vmax-primary" aria-label="Copy full invite link" onClick={() => void copy(webInvite(invite), "link")}>
                  {copyState === "link" ? <Check size={16} /> : <Copy size={16} />}
                  {copyState === "link" ? "Copied" : "Copy invite link"}
                </button>
                {(!internet || auto) && telemetry.room_code && <button type="button" className="vmax-secondary vmax-mono" aria-label="Copy room code" onClick={() => void copy(telemetry.room_code!, "code")}>
                  {copyState === "code" ? "Code copied" : telemetry.room_code}
                </button>}
              </div>
              {copyState === "failed" && <p className="vmax-status" role="status">Select the link and copy it manually.</p>}
            </div>
            {auto && <OneTimeInvite start={startWith} />}
          </section>
        )}

        {connected && (
          <dl className="vmax-tiles">
            <div className="vmax-glass-card" title={connectionPathWhy(telemetry.connection_path, telemetry.relayed, telemetry.active_peer_addr)}><dt>Path</dt><dd>{connectionPathLabel(telemetry.connection_path, telemetry.relayed)}</dd></div>
            <div className="vmax-glass-card"><dt>Ping</dt><dd>{telemetry.rtt_ms.toFixed(1)} ms</dd></div>
            <div className="vmax-glass-card"><dt>FPS</dt><dd>{hardware.fps}</dd></div>
            <div className="vmax-glass-card"><dt>Bitrate</dt><dd>{bitrate} Mbps</dd></div>
          </dl>
        )}
        {connected && (
          <div className="flex items-start gap-2.5" role="status">
            <span className="stream-health mt-1.5" data-level={health.level} aria-hidden="true" />
            <div><p>{health.text}</p>{health.fix && <p className="vmax-status">{health.fix}</p>}</div>
          </div>
        )}

        {connected && (
          <section className="vmax-glass-card vmax-form" aria-label="Guests">
            <div className="vmax-row-tight">
              <h2 className="vmax-section-label">Guests</h2>
              {watchOnly ? <p className="vmax-status">Guests can only watch a Chromebook</p> : <div className="vmax-chip-row">
                <button type="button" className="vmax-secondary" aria-pressed={exclusiveInput} disabled={hostOnlyInput}
                  title="One person at a time on the keyboard and mouse. Yours always come first."
                  onClick={() => {
                    setInputError("");
                    void onExclusiveInput(!exclusiveInput).catch((err) => setInputError(String(err)));
                  }}>
                  One at a time
                </button>
                <button type="button" className="vmax-secondary" aria-pressed={hostOnlyInput} title="Guests can only watch. Ctrl+Shift+Backspace turns this on, also while you play."
                  onClick={() => {
                    setInputError("");
                    void onToggleHostOnly().catch((err) => setInputError(String(err)));
                  }}>
                  Only I control this PC
                </button>
                {privacy && ([["hide", "Hide this screen", "Black here while someone is connected. They still see it."],
                  ["lock", "Lock when they leave", "Locks this PC once the last guest is gone, unless you are using it."]] as const).map(([option, label, hint]) => (
                  <button key={option} type="button" className="vmax-secondary" aria-pressed={privacy[option]} title={hint}
                    onClick={() => {
                      setInputError("");
                      void onPrivacy({ ...privacy, [option]: !privacy[option] }).catch((err) => setInputError(String(err)));
                    }}>{label}</button>
                ))}
              </div>}
            </div>

            {guests.length > 0 && (
              <ul className="vmax-guest-list" aria-label="Guests">
                {guests.map((guest) => {
                  const mine = slotPermissions[guest.slot] ?? guest.limits ?? startWith;
                  const controls = !hostOnlyInput && (mine.keyboard || mine.mouse || mine.controller);
                  const name = guest.name ?? `Player ${guest.slot + 1}`;
                  const matchedFriend = friends?.find((item) => item.status === "accepted" && sameGuestName(guest.name, item.name));
                  return (
                    <li key={guest.slot}>
                      <UserAvatar name={name} avatar={matchedFriend?.avatar} />
                      <span className="vmax-guest-text">
                        <b className="inline-flex flex-wrap items-center gap-1.5">
                          <span>{name}</span>
                          {matchedFriend?.badge?.vip && <VipCrown badge={matchedFriend.badge} />}
                          {exclusiveInput && turn === guest.slot && <span className="vmax-chip vmax-chip-accent">In control</span>}
                        </b>
                        <small>{controls ? "Can control" : "View only"} · Player {guest.slot + 1} · {guest.rtt_ms > 0 ? `${Math.round(guest.rtt_ms)} ms` : "—"}</small>
                      </span>
                      {!watchOnly && auto && <button type="button" className={controls ? "vmax-secondary" : "vmax-primary"} aria-label={controls ? `Let ${name} only watch` : `Give ${name} control`}
                        onClick={() => {
                          setInputError("");
                          void onControl(guest.slot, !controls).catch((err) => setInputError(String(err)));
                        }}>{controls ? "Take back" : "Give control"}</button>}
                      <span className="vmax-guest-perms" role="group" aria-label={`What ${name} can use`}>
                        {INPUTS.map(([device, label, Icon]) => (
                          <button key={device} type="button" className="vmax-icon-button" aria-label={`${label} for ${name}`} title={label} aria-pressed={mine[device] && !hostOnlyInput}
                            disabled={hostOnlyInput}
                            onClick={() => {
                              setInputError("");
                              void onSlotPermissions(guest.slot, { ...mine, [device]: !mine[device] }).catch((err) => setInputError(String(err)));
                            }}><Icon size={15} /></button>
                        ))}
                        <button type="button" className="vmax-icon-button" aria-label={`${name} may change screens`} title="May change screens" aria-pressed={!!screenSlots[guest.slot]}
                          onClick={() => {
                            setInputError("");
                            void onScreenSlot(guest.slot, !screenSlots[guest.slot]).catch((err) => setInputError(String(err)));
                          }}><MonitorCog size={15} /></button>
                        {auto && <button type="button" className="vmax-icon-button vmax-danger-button" aria-label={`Remove ${name}`} title="Remove" disabled={removing === guest.slot}
                          onClick={() => {
                            setRemoving(guest.slot);
                            void onRemoveGuest(guest.slot).catch((err) => setInputError(String(err))).finally(() => setRemoving(null));
                          }}><UserX size={15} /></button>}
                      </span>
                    </li>
                  );
                })}
              </ul>
            )}
          </section>
        )}

        {connected && social.me !== null && (
          <div className="vmax-glass-card vmax-host-social"><SocialPanel social={social} overlay={gameOverlay} tools={tools} room={voice} /></div>
        )}

        {logs.some((entry) => entry.summary.includes("ViGEmBus")) && (
          <div role="alert" className="flex items-center justify-between gap-3 rounded-xl border border-amber-500/50 bg-amber-500/15 px-3 py-2 text-sm text-[var(--vmax-text)]">
            <span>Controllers need the free ViGEmBus driver on this PC.</span>
            <button type="button" onClick={() => void openUrl(CONTROLLER_DRIVER_URL).catch(() => {})}
              className="flex shrink-0 items-center gap-1.5 rounded-lg bg-amber-500 px-3 py-1.5 font-medium text-zinc-950 hover:bg-amber-400">
              <Download size={15} /> Download driver
            </button>
          </div>
        )}
        <details className="vmax-disclosure">
          <summary>Stream details<ChevronDown size={15} /></summary>
          <div className="vmax-form">
            <dl className="vmax-metrics">
              <div><dt>Packet loss</dt><dd>{telemetry.packet_loss_pct.toFixed(1)}%</dd></div>
              <div><dt>Encoder</dt><dd>{hardware.encodeLatencyMs.toFixed(1)} ms</dd></div>
              {qos && <div><dt>Packet priority</dt><dd>{qos}</dd></div>}
            </dl>
            <PingGraph samples={pingSamples} currentMs={telemetry.rtt_ms} minMs={telemetry.min_rtt_ms} />
            <HardwareStats stats={hardware} rnnoiseEnabled={config.audio.aiNoiseSuppression} />
            <DiagnosticsButtons build={hostReport} />
            {logs.length > 0 && <ul className="vmax-logs">{logs.map((entry, index) => <li key={entry.ts_ms + ":" + index}>{entry.channel} · {entry.summary}</li>)}</ul>}
          </div>
        </details>
      </section>
    </main>
  );
}


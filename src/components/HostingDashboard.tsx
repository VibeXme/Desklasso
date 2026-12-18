import { useState } from "react";
import { Check, Copy, Download, Gamepad2, Globe, Keyboard, MousePointer2, Square, UserX, Users, Wifi } from "lucide-react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { QRCodeSVG } from "qrcode.react";
import { connectionPathLabel, type ConnectionPhase, type HardwareTelemetry, type NetworkTelemetry, type PacketLogEntry, type VmaXConfig } from "../types";
import { sameGuestName, type Friend } from "../lib/friends";
import { diagnose } from "../lib/streamHealth";
import { HardwareStats } from "./HardwareStats";
import { PingGraph } from "./PingGraph";
import { UserAvatar } from "./UserAvatar";
import { VipCrown } from "./VipCrown";

// The free, signed installer for the virtual Xbox controller driver guests play through.
const CONTROLLER_DRIVER_URL = "https://github.com/nefarius/ViGEmBus/releases/latest";

interface HostingDashboardProps {
  telemetry: NetworkTelemetry;
  hardware: HardwareTelemetry;
  pingSamples: number[];
  config: VmaXConfig;
  logs: PacketLogEntry[];
  busy: boolean;
  onStopHosting: () => void;
  onOpenFriends?: () => void;
  hostOnlyInput: boolean;

  onToggleHostOnly: () => Promise<void>;
  guestPermissions: GuestPermissions;
  onGuestPermissions: (permissions: GuestPermissions) => Promise<void>;
  switchingToApprovedHosting: boolean;
  /** Limits set for one guest, by player slot (missing = everything the global settings allow). */
  slotPermissions: Record<number, GuestPermissions>;
  onSlotPermissions: (slot: number, permissions: GuestPermissions) => Promise<void>;
  onRemoveGuest: (slot: number) => Promise<void>;
  /** Guests recognised as friends, by slot. */
  friendSlots: Record<number, string>;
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
const INPUTS = [
  ["controller", "Controller", Gamepad2],
  ["keyboard", "Keyboard", Keyboard],
  ["mouse", "Mouse", MousePointer2],
] as const;

export function HostingDashboard({ telemetry, hardware, pingSamples, config, logs, busy, onStopHosting, onOpenFriends, switchingToApprovedHosting, hostOnlyInput, onToggleHostOnly, guestPermissions, onGuestPermissions, slotPermissions, onSlotPermissions, onRemoveGuest, friendSlots, friends, resolutionLabel }: HostingDashboardProps) {
  const [copyState, setCopyState] = useState<"link" | "code" | "failed" | null>(null);
  const connected = telemetry.phase === "connected";
  const [inputError, setInputError] = useState("");
  const [updatingInput, setUpdatingInput] = useState(false);
  const [removing, setRemoving] = useState<number | null>(null);
  const auto = telemetry.invite_uri?.startsWith("vmax://join/auto?") ?? false;
  const invite = (telemetry.phase === "waiting_for_peer" || (auto && connected)) && !telemetry.saved_session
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

  const guests = telemetry.guests ?? [];
  const ownerSlot = guests.length ? Math.min(...guests.map((item) => item.slot)) : null;
  const playerCount = auto ? telemetry.active_players ?? guests.length : connected ? 1 : 0;
  const bitrate = (connected ? telemetry.target_bitrate_bps / 1_000_000 : config.video.bitrateMbps).toFixed(1);

  return (
    <main className="vmax-lobby vmax-workspace-content">
      <section className="vmax-panel vmax-host-panel">
        <header className="vmax-page-head">
          <div>
            <p className="vmax-kicker"><span className="vmax-live-dot" data-live={connected} aria-hidden="true" />{connected ? "Live" : PHASE_LABEL[telemetry.phase]}</p>
            <h1>Hosting live session</h1>
            <p role="status">{resolutionLabel} · {config.video.framerate} FPS · {bitrate} Mbps · {playerCount}/{auto ? 4 : 1} {auto ? "players" : "viewer"} connected</p>
          </div>
          <div className="vmax-chip-row">
            {onOpenFriends && <button type="button" className="vmax-secondary" onClick={onOpenFriends}><Users size={16} /> Save as friend</button>}
            <button type="button" className="vmax-secondary vmax-danger-button" disabled={busy} onClick={onStopHosting}><Square size={15} /> {switchingToApprovedHosting ? "Switch to friends-only hosting" : "Stop hosting"}</button>
          </div>
        </header>

        {telemetry.last_error && <p className="vmax-error" role="alert">{telemetry.last_error}</p>}
        {inputError && <p className="vmax-error" role="alert">{inputError}</p>}

        {invite && (
          <section className="vmax-glass-card vmax-invite">
            <div className="vmax-qr"><QRCodeSVG value={invite} size={124} level="M" /></div>
            <div className="vmax-form">
              <p className="vmax-section-label">{internet ? <Globe size={14} /> : <Wifi size={14} />} {internet ? "Local & internet invite" : "Local only · internet relay unavailable"}</p>
              <p className="vmax-status">{auto ? "Link joins at once. Code asks you first." : "Share only with people you trust."}</p>
              <input id="vmax-share-link" aria-label="Invite link" readOnly value={invite} onFocus={(event) => event.currentTarget.select()} />
              <div className="vmax-chip-row">
                <button type="button" className="vmax-primary" aria-label="Copy full invite link" onClick={() => void copy(invite, "link")}>
                  {copyState === "link" ? <Check size={16} /> : <Copy size={16} />}
                  {copyState === "link" ? "Copied" : "Copy invite link"}
                </button>
                {(!internet || auto) && telemetry.room_code && <button type="button" className="vmax-secondary vmax-mono" aria-label="Copy room code" onClick={() => void copy(telemetry.room_code!, "code")}>
                  {copyState === "code" ? "Code copied" : telemetry.room_code}
                </button>}
              </div>
              {copyState === "failed" && <p className="vmax-status" role="status">Select the link and copy it manually.</p>}
            </div>
          </section>
        )}

        {connected && (
          <dl className="vmax-tiles">
            <div className="vmax-glass-card"><dt>Path</dt><dd>{connectionPathLabel(telemetry.connection_path, telemetry.relayed, telemetry.active_peer_addr)}</dd></div>
            <div className="vmax-glass-card"><dt>Round-trip ping</dt><dd>{telemetry.rtt_ms.toFixed(1)} ms</dd></div>
            <div className="vmax-glass-card"><dt>Encoder output</dt><dd>{hardware.fps} FPS</dd></div>
            <div className="vmax-glass-card"><dt>Target bitrate</dt><dd>{bitrate} Mbps</dd></div>
          </dl>
        )}
        {connected && (
          <div className="flex items-start gap-2.5" role="status">
            <span className="stream-health mt-1.5" data-level={health.level} aria-hidden="true" />
            <div><p>{health.text}</p>{health.fix && <p className="vmax-status">{health.fix}</p>}</div>
          </div>
        )}

        {connected && (
          <section className="vmax-glass-card vmax-form" aria-label="Guest input controls">
            <fieldset className="vmax-form" disabled={updatingInput}>
              <legend className="vmax-section-label">Guest input controls</legend>
              
              <div className="vmax-chip-row">
                {INPUTS.map(([device, label, Icon]) => (
                  <label key={device} className="vmax-check">
                    <input type="checkbox" checked={guestPermissions[device]} disabled={hostOnlyInput} onChange={(event) => {
                      setInputError("");
                      setUpdatingInput(true);
                      void onGuestPermissions({ ...guestPermissions, [device]: event.target.checked })
                        .catch((err) => setInputError(String(err))).finally(() => setUpdatingInput(false));
                    }} /><Icon size={15} /> {label}
                  </label>
                ))}
                <button type="button" className="vmax-secondary" aria-pressed={hostOnlyInput}
                  onClick={() => {
                    setInputError("");
                    void onToggleHostOnly().catch((err) => setInputError(String(err)));
                  }}>
                  {hostOnlyInput ? "Give guests control back" : "Only I control this PC"}
                </button>
              </div>
            </fieldset>

            {guests.length > 0 && (
              <ul className="vmax-guest-list" aria-label="Guests">
                {guests.map((guest) => {
                  const mine = slotPermissions[guest.slot] ?? ALL_INPUT;
                  const name = guest.name ?? `Player ${guest.slot + 1}`;
                  const matchedFriend = friends?.find((item) => item.status === "accepted" && sameGuestName(guest.name, item.name));
                  return (
                    <li key={guest.slot}>
                      <UserAvatar name={name} avatar={matchedFriend?.avatar} />
                      <span className="vmax-guest-text">
                        <b className="inline-flex flex-wrap items-center gap-1.5">
                          <span>{name}</span>
                          {matchedFriend?.badge?.vip && <VipCrown badge={matchedFriend.badge} />}
                          {friendSlots[guest.slot] && <span className="vmax-chip">Friend</span>}
                        </b>
                        <small>Controller slot {guest.slot + 1}{guest.slot === ownerSlot ? " · keyboard and mouse" : ""} · {guest.rtt_ms > 0 ? `${Math.round(guest.rtt_ms)} ms` : "—"}</small>
                      </span>
                      <span className="vmax-guest-perms" role="group" aria-label={`What ${name} can use`}>
                        {INPUTS.map(([device, label, Icon]) => (
                          <button key={device} type="button" className="vmax-icon-button" aria-label={`${label} for ${name}`} aria-pressed={mine[device] && guestPermissions[device] && !hostOnlyInput}
                            disabled={hostOnlyInput || !guestPermissions[device]}
                            onClick={() => {
                              setInputError("");
                              void onSlotPermissions(guest.slot, { ...mine, [device]: !mine[device] }).catch((err) => setInputError(String(err)));
                            }}><Icon size={15} /></button>
                        ))}
                        {auto && <button type="button" className="vmax-icon-button vmax-danger-button" aria-label={`Remove ${name}`} disabled={removing === guest.slot}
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

        {telemetry.saved_session && !connected && <p className="vmax-status">Waiting for an approved device.</p>}

        {logs.some((entry) => entry.summary.includes("ViGEmBus")) && (
          <div role="alert" className="flex items-center justify-between gap-3 rounded-xl border border-amber-500/50 bg-amber-500/15 px-3 py-2 text-sm text-[var(--vmax-text)]">
            <span>Guests can't use a controller: this PC is missing the free ViGEmBus controller driver.</span>
            <button type="button" onClick={() => void openUrl(CONTROLLER_DRIVER_URL).catch(() => {})}
              className="flex shrink-0 items-center gap-1.5 rounded-lg bg-amber-500 px-3 py-1.5 font-medium text-zinc-950 hover:bg-amber-400">
              <Download size={15} /> Download driver
            </button>
          </div>
        )}
        <details className="vmax-disclosure">
          <summary>Stream details</summary>
          <div className="vmax-form">
            <dl className="vmax-metrics">
              <div><dt>Target</dt><dd>{(connected ? telemetry.target_bitrate_bps / 1_000_000 : config.video.bitrateMbps).toFixed(1)} Mbps</dd></div>
              <div><dt>Packet loss</dt><dd>{telemetry.packet_loss_pct.toFixed(1)}%</dd></div>
              <div><dt>Encoder</dt><dd>{hardware.encodeLatencyMs.toFixed(1)} ms</dd></div>
            </dl>
            <PingGraph samples={pingSamples} currentMs={telemetry.rtt_ms} minMs={telemetry.min_rtt_ms} />
            <HardwareStats stats={hardware} rnnoiseEnabled={config.audio.aiNoiseSuppression} />
            {logs.length > 0 && <ul className="vmax-logs">{logs.map((entry, index) => <li key={entry.ts_ms + ":" + index}>{entry.channel} · {entry.summary}</li>)}</ul>}
          </div>
        </details>
      </section>
    </main>
  );
}


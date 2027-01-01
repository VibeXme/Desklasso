export type SessionRole = "host" | "client";
export type ConnectionPath = "direct_lan" | "direct_mesh" | "lan_raw_udp" | "direct_raw_udp" | "direct_internet" | "turn" | "relay";

export function connectionPathLabel(path: ConnectionPath | null | undefined, relayed: boolean) {
  if (relayed || path === "turn" || path === "relay") return "RELAY";
  if (path === "direct_lan" || path === "lan_raw_udp") return "DIRECT LAN";
  return path === "direct_mesh" ? "DIRECT MESH" : "DIRECT P2P";
}

/** Why the stream takes this way, for the label's tooltip. */
export function connectionPathWhy(path: ConnectionPath | null | undefined, relayed: boolean, peerAddr?: string | null, relayReason?: string | null) {
  switch (connectionPathLabel(path, relayed)) {
    case "RELAY": return `A relay passes the encrypted stream on. ${relayReason ?? "No direct way was found"}.`;
    case "DIRECT LAN": return "Both are on the same network, so nothing goes over the internet.";
    case "DIRECT MESH": return "Your private network (Tailscale, ZeroTier or WireGuard) answered first.";
    default: {
      // "[v6]:port" or a bare IPv6 host has more than one ':'; "v4:port" has exactly one.
      const ipv6 = !!peerAddr && (peerAddr.startsWith("[") || peerAddr.split(":").length > 2);
      return `Straight over the internet${peerAddr ? ipv6 ? " by IPv6" : " by IPv4" : ""}, with no server in between.`;
    }
  }
}

export type ConnectionPhase =
  | "idle"
  | "discovering_nat"
  | "waiting_for_peer"
  | "hole_punching"
  | "quic_handshake"
  | "connected"
  | "disconnected"
  | "failed";

export type CongestionState =
  | "stable"
  | "ramping_up"
  | "mild_congestion"
  | "severe_congestion"
  | "cooldown";

export interface GuestTelemetry {
  slot: number;
  name: string | null;
  rtt_ms: number;
  /** Set by the one-time link this guest came with. */
  limits?: { keyboard: boolean; mouse: boolean; controller: boolean } | null;
}

export interface NetworkTelemetry {
  role: SessionRole | null;
  phase: ConnectionPhase;
  room_code: string | null;
  invite_uri: string | null;
  local_udp_addr: string | null;
  public_reflexive_addr: string | null;
  active_peer_addr: string | null;
  relayed: boolean;
  connection_path?: ConnectionPath | null;
  /** Why the stream goes through a relay, when it does. */
  relay_reason?: string | null;
  active_players?: number;
  /** Viewers watching this host, with the name each gave and its ping. */
  guests?: GuestTelemetry[];
  player_slot?: number | null;
  cert_fingerprint: string | null;
  rtt_ms: number;
  min_rtt_ms: number;
  packet_loss_pct: number;
  peer_packet_loss_pct?: number | null;
  target_bitrate_bps: number;
  media_bitrate_mbps?: number;
  congestion_state: CongestionState;
  video_frames_tx: number;
  video_frames_rx: number;
  video_packets_rx?: number;
  video_frames_dropped: number;
  /** How often this viewer asked for a whole new picture. */
  keyframe_requests?: number;
  fec_recovered_shards: number;
  udp_receive_ring_drops?: number;
  udp_missing_data_packets?: number;
  audio_packets_tx: number;
  audio_packets_rx: number;
  input_events_tx: number;
  input_events_rx: number;
  last_error: string | null;
}

export interface SavedNetwork {
  name: string;
  endpoint: string;
}

export interface SavedConnections {
  networks: SavedNetwork[];
}

/** A hosting peer found by scanning the local network. */
export interface DiscoveredHost {
  code: string;
  endpoint: string;
  name: string | null;
  addr: string;
}

/** A joinable room listed by a signaling relay. */
export interface RelayRoom {
  code: string;
  name?: string | null;
}

export type SavedConnectionUpdate =
  | { kind: "save_network"; name: string; endpoint: string }
  | { kind: "remove_network"; endpoint: string };

export interface LocalRelayStatus {
  running: boolean;
  ws_url: string | null;
  lan_ws_url: string | null;
}

export interface PacketLogEntry {
  ts_ms: number;
  channel: string;
  direction: string;
  summary: string;
}

export interface HardwareTelemetry {
  /** Pictures the host left out each second because the network was full. */
  skippedFps?: number;
  nvencLoadPct: number;
  vramUsedGb: number;
  vramTotalGb: number;
  cpuLoadPct: number;
  encodeLatencyMs: number;
  decodeLatencyMs: number;
  fps: number;
  pipelineLabel?: string;
}

export interface ParsecTelemetryPayload {
  /** These three are 0 when not measured. */
  captureMs: number;
  smoothingMs: number;
  renderMs: number;
  decodeMs: number;
  encodeMs: number;
  networkMs: number;
  bitrateMbps: number;
  pipelineLabel: string;
}

export type TouchAction = "tap" | "down" | "up" | "context" | "drag";

export type RemoteInputPayload =
  | { kind: "mouse_move_rel"; dx: number; dy: number }
  | { kind: "mouse_move_abs"; xNorm: number; yNorm: number }
  | { kind: "pen"; xNorm: number; yNorm: number; pressure: number; tiltX: number; tiltY: number; state: number }
  | { kind: "touch_pointer"; xNorm: number; yNorm: number; action: TouchAction; tapId: number }
  | { kind: "mouse_button"; button: number; pressed: boolean }
  | { kind: "mouse_wheel"; deltaX: number; deltaY: number }
  | { kind: "key"; scanCode: number; pressed: boolean; modifiers: number };

/**
 * Stream size ceiling. `native` keeps the host's display resolution (up to
 * 8K); the others cap the encoded picture at a fixed height.
 */
export type ResolutionOption = "native" | "720p" | "1080p" | "1440p" | "4K";
export type FramerateOption = 30 | 60 | 90 | 120 | 144;
export type EncoderMode = "hardware" | "software";
export type FramePacing = "balanced" | "motion" | "detail";
export type AudioBitrateKbps = 96 | 128 | 192 | 320;
export type TransportProtocol = "auto" | "quic" | "raw_udp";

export type UpscalingMode =
  | "off"
  | "auto"
  | "ultra_quality"
  | "quality"
  | "balanced"
  | "performance";

export interface NvencSettings {
  preset: number;
  vbr: boolean;
  vbvFrames: number;
  aqStrength: number;
  minQp: number;
  quarterPass: boolean;
  intraRefresh: boolean;
  refreshPeriod: number;
  refreshFrames: number;
}

export interface StreamVideoSettings {
  hostUploadMbps: number;
  strictQuality: boolean;
  resolution: ResolutionOption;
  framerate: FramerateOption;
  bitrateMbps: number;
  encoder: EncoderMode;
  /** Name of the graphics card the host encodes on; empty picks one automatically. */
  encoderGpu: string;
  framePacing: FramePacing;
  /** Hardware sharpening after scaling, 0-100. */
  sharpness: number;
  viewerSharpness: number;
  /** Spatial reconstruction tier (FSR render scale). */
  upscaling: UpscalingMode;
  /** How the Windows viewer draws: auto | d3d11 | d3d12 | vulkan | opengl. Applies at next start. */
  renderer: GraphicsBackend;
  /** Stream at the host's resolution; never downscale for bandwidth. */
  lockResolution: boolean;
  /** Keep the target frame rate even when the desktop is static. */
  constantFps: boolean;
  /** Use the whole configured bitrate; ignore congestion back-off. */
  unlimitedBitrate: boolean;
  nvenc: NvencSettings;
  codec: "auto" | "h264" | "hevc" | "hevc_main10" | "av1";
  chroma: "420" | "444";
}

export type GraphicsBackend = "auto" | "d3d11" | "d3d12" | "vulkan" | "opengl";

export interface AudioSettings {
  streamComputerAudio: boolean;
  outputDeviceId: string;
  gameOnly: boolean;
  excludeDiscord: boolean;
  /** More programs guests do not hear: "teams, zoom". */
  excludeApps: string;
  gamePid: string;
  aiNoiseSuppression: boolean;
  bitrateKbps: AudioBitrateKbps;
}

export type CongestionSensitivity = "balanced" | "low_latency" | "quality";

export interface NetworkSettings {
  protocol: TransportProtocol;
  fecRedundancyPct: number;
  hardwareCursor: boolean;
  packetWindowMs: number;
  congestionSensitivity: CongestionSensitivity;
  /** Optional TURN relay (turn:host:3478) so relayed sessions stay on UDP. */
  turnServer?: string;
  turnUsername?: string;
  turnPassword?: string;
  /** Self-hosted UDP relay host:port (desklasso-relay). Empty = unused. */
  customRelayUrl: string;
  /** Stop using the Cloudflare TURN relay once this month's usage nears the free cap. */
  pauseCloudflareAtLimit: boolean;
  /** Mark real-time packets as high priority. Belongs to this device's network, so it does not sync. */
  qosEnabled: boolean;
  /** Stop marking by itself when the connection gets worse. */
  qosAutoFallback: boolean;
}

export interface CustomizationSettings {
  statsOverlay: boolean;
  theme: "neon" | "blue" | "mono";
  controllerOpacity: number;
  controllerSize: number;
  hapticsEnabled: boolean;
  hapticsIntensity: number;
  /** Longer playout buffer on this device: fewer stutters, more delay. */
  smoothest: boolean;
}

/**
 * Central configuration object designed to synchronize directly with the Rust backend.
 */
export interface VmaXConfig {
  video: StreamVideoSettings;
  audio: AudioSettings;
  network: NetworkSettings;
  customization: CustomizationSettings;
}

export interface SyncStatus {
  configured: boolean;
  signed_in: boolean;
  email: string | null;
  google: boolean;
}

/** One of the account's own PCs. `invite` is its live invite or wake link. */
export interface AccountDevice {
  id: string;
  name: string;
  platform: string;
  invite: string | null;
  updated: number;
}

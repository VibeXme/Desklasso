/**
 * One-click stream diagnostics.
 *
 * The report is plain text on purpose: it is meant to be pasted back verbatim,
 * with no parsing, and it carries exactly the numbers that separate a network
 * problem from an encoder or presentation problem. Everything here is
 * best-effort — an unknown value prints as an em dash rather than a zero, so a
 * missing number can never be mistaken for a healthy one.
 */

/**
 * The codec named in the host's pipeline label ("Hardware H.264 1920x1080 ..."), or null.
 *
 * The native decoders take frames before the page sees them, so the page's own codec label
 * never leaves its H.265 default there; the host's label says what it actually encodes.
 */
export function codecFromPipeline(label?: string | null): string | null {
  const match = label?.match(/\b(AV1|H\.264|H\.265|HEVC)\b/i);
  if (!match) return null;
  return match[1].toUpperCase() === "HEVC" ? "H.265" : match[1].toUpperCase();
}

/** The delay from screen to screen, or null while a part every stream has is still unknown. */
export function totalDelay(needed: (number | null)[], extra: (number | null)[]): number | null {
  if (needed.includes(null)) return null;
  return [...needed, ...extra].reduce<number>((sum, part) => sum + (part ?? 0), 0);
}

export interface StreamDiagnostics {
  /** Host pipeline label, including which low-latency requests the encoder accepted. */
  pipelineLabel?: string | null;
  codec?: string | null;
  /** Resolution the host was asked for, as configured in settings. */
  requestedResolution?: string | null;
  decodedWidth?: number;
  decodedHeight?: number;
  displayWidth?: number;
  displayHeight?: number;
  fps?: number | null;
  bitrateMbps?: number | null;
  /** The viewer's own bitrate cap; null means the host's limit applies. */
  bitrateCapMbps?: number | null;
  /** The rate the host is aiming for, from 7.0.6 hosts; 0 or missing when unknown. */
  hostTargetMbps?: number | null;
  rttMs?: number | null;
  networkMs?: number | null;
  packetLossPct?: number | null;
  jitterMs?: number | null;
  /** How the router hands out ports, see the `nat_type` command. */
  natType?: string | null;
  /** Where frames and packets went missing, named and counted. */
  drops?: Record<string, number | null | undefined>;
  decodeMs?: number | null;
  encodeMs?: number | null;
  captureMs?: number | null;
  smoothingMs?: number | null;
  renderMs?: number | null;
  /** All of these and the one-way network time added up. */
  totalMs?: number | null;
  /** Whole new pictures this viewer asked for in the last minute. */
  keyframesPerMinute?: number | null;
  presentIntervalMs?: number | null;
  presentJitterMs?: number | null;
  supersededFrames?: number | null;
  transport?: string | null;
  /** Why the stream goes through a relay. */
  relayReason?: string | null;
  /** Packet marking, see `qosLabel`; null while it is off. */
  qos?: string | null;
  /** True when the Android MediaCodec surface feeds the screen instead of WebCodecs. */
  nativePath?: boolean;
  /** Why the Windows viewer plays through WebCodecs instead. */
  nativeProblem?: string | null;
  sharpness?: number | null;
  /** True when the client is decoding on the GPU rather than in software. */
  hardwareDecode?: boolean | null;
}

export interface DiagnosticsContext {
  version?: string | null;
  now?: Date;
  userAgent?: string;
  platform?: string;
  devicePixelRatio?: number;
}

const UNKNOWN = "—";

function fixed(value: number | null | undefined, digits: number): string | null {
  return typeof value === "number" && Number.isFinite(value) ? value.toFixed(digits) : null;
}

function ms(value: number | null | undefined, digits = 2): string {
  const text = fixed(value, digits);
  return text === null ? UNKNOWN : `${text} ms`;
}

function bps(value: number | null | undefined): string {
  const text = fixed(value, 2);
  return text === null ? UNKNOWN : `${text} Mbps`;
}

function pct(value: number | null | undefined, digits = 1): string {
  const text = fixed(value, digits);
  return text === null ? UNKNOWN : `${text} %`;
}

function size(width: number | undefined, height: number | undefined): string {
  return typeof width === "number" && typeof height === "number" && width > 0 && height > 0
    ? `${width}x${height}`
    : UNKNOWN;
}

function text(value: string | null | undefined): string {
  const trimmed = value?.trim();
  return trimmed ? trimmed : UNKNOWN;
}

function line(key: string, value: string): string {
  return `  ${key.padEnd(10)} ${value}`;
}

/**
 * Renders the copyable report. Section order follows the order in which a
 * stream breaks down: what was encoded, what crossed the network, and what the
 * client managed to show.
 */
export function buildDiagnosticsReport(
  snapshot: StreamDiagnostics,
  context: DiagnosticsContext = {},
): string {
  const now = context.now ?? new Date();
  const version = context.version?.trim() || UNKNOWN;
  const ua = (context.userAgent ?? "").trim();
  // Android's WebView reports its platform as "Linux aarch64".
  const platform = /Android/i.test(ua) ? "Android" : context.platform?.trim() || UNKNOWN;

  const decoder = snapshot.nativePath
    ? /^win/i.test(platform) ? "D3D11 hardware (native)" : "MediaCodec (native surface)"
    : snapshot.hardwareDecode === false
      ? "WebCodecs (software)"
      : snapshot.hardwareDecode === true
        ? "WebCodecs (hardware)"
        : "WebCodecs";

  const present =
    typeof snapshot.presentIntervalMs === "number" && snapshot.presentIntervalMs > 0
      ? `${ms(snapshot.presentIntervalMs)} ± ${fixed(snapshot.presentJitterMs, 2) ?? UNKNOWN}`
      : UNKNOWN;
  const superseded =
    typeof snapshot.supersededFrames === "number"
      ? ` (${snapshot.supersededFrames} superseded frames)`
      : "";

  const display =
    typeof context.devicePixelRatio === "number"
      ? `${size(snapshot.displayWidth, snapshot.displayHeight)} @ ${context.devicePixelRatio.toFixed(2)}x dpr`
      : size(snapshot.displayWidth, snapshot.displayHeight);

  const lines = [
    "Desklasso diagnostics",
    line("time", now.toISOString()),
    line("version", version),
    line("client", platform),
    ua ? line("agent", ua.length > 180 ? `${ua.slice(0, 177)}...` : ua) : null,
    "",
    "[encoder]",
    line("pipeline", text(snapshot.pipelineLabel)),
    line("codec", text(snapshot.codec)),
    line("requested", text(snapshot.requestedResolution)),
    line("decoded", size(snapshot.decodedWidth, snapshot.decodedHeight)),
    line("fps", typeof snapshot.fps === "number" ? String(snapshot.fps) : UNKNOWN),
    line("bitrate", bps(snapshot.bitrateMbps)),
    snapshot.hostTargetMbps ? line("target", bps(snapshot.hostTargetMbps)) : null,
    snapshot.bitrateCapMbps !== undefined ? line("cap", snapshot.bitrateCapMbps === null ? "none (host decides)" : bps(snapshot.bitrateCapMbps)) : null,
    "",
    "[network]",
    line("path", text(snapshot.transport)),
    snapshot.relayReason ? line("why relay", snapshot.relayReason) : null,
    line("nat", text(snapshot.natType)),
    snapshot.qos ? line("qos", snapshot.qos) : null,
    line("rtt", ms(snapshot.rttMs)),
    line("jitter", ms(snapshot.jitterMs)),
    line("one-way", ms(snapshot.networkMs)),
    line("tx loss", pct(snapshot.packetLossPct)),
    "",
    "[drops]",
    ...Object.entries(snapshot.drops ?? {}).map(([name, count]) => line(name, typeof count === "number" ? String(count) : UNKNOWN)),
    "",
    "[client]",
    line("decoder", decoder),
    snapshot.nativeProblem ? line("why", snapshot.nativeProblem) : null,
    line("decode", ms(snapshot.decodeMs)),
    line("encode", ms(snapshot.encodeMs)),
    line("capture", ms(snapshot.captureMs)),
    line("smoothing", ms(snapshot.smoothingMs)),
    line("render", ms(snapshot.renderMs)),
    line("total", ms(snapshot.totalMs)),
    line("keyframes", typeof snapshot.keyframesPerMinute === "number" ? `${snapshot.keyframesPerMinute} asked for in the last minute` : UNKNOWN),
    line("present", `${present}${superseded}`),
    line("display", display),
    line("sharpness", typeof snapshot.sharpness === "number" ? String(snapshot.sharpness) : UNKNOWN),
  ].filter((entry): entry is string => entry !== null);

  return `${lines.join("\n")}\n`;
}

export interface HostDiagnostics {
  version?: string | null;
  now?: Date;
  pipeline?: string;
  encodeMs: number;
  fps: number;
  targetMbps: number;
  path: string;
  natType?: string | null;
  qos?: string | null;
  /** Null for a hosted room without a guest. */
  rttMs: number | null;
  lossPct: number;
  /** Round trips of everyone watching; names stay out, the report gets posted in public. */
  guestsMs: number[];
  /** The newest events, oldest first. */
  events: string[];
}

/** The same report from the host's side. */
export function buildHostReport(host: HostDiagnostics): string {
  return [
    "Desklasso host diagnostics",
    line("time", (host.now ?? new Date()).toISOString()),
    line("version", text(host.version)),
    "",
    "[encoder]",
    line("pipeline", text(host.pipeline)),
    line("encode", ms(host.encodeMs)),
    line("fps", String(host.fps)),
    line("target", bps(host.targetMbps)),
    "",
    "[network]",
    line("path", text(host.path)),
    line("nat", text(host.natType)),
    ...(host.qos ? [line("qos", host.qos)] : []),
    line("rtt", ms(host.rttMs)),
    line("loss", pct(host.lossPct)),
    line("guests", host.guestsMs.length ? host.guestsMs.map((rtt) => ms(rtt, 0)).join(", ") : "none"),
    "",
    "[events]",
    ...(host.events.length ? host.events.map((event) => `  ${event}`) : ["  none"]),
    "",
  ].join("\n");
}

/** The report for a problem outside a stream. */
export function buildAppReport(natType: string | null, problem?: string | null, now = new Date()): string {
  return [
    "Desklasso diagnostics",
    line("time", now.toISOString()),
    line("nat", text(natType)),
    ...(problem ? [line("problem", problem)] : []),
    "",
  ].join("\n");
}

/**
 * Copies `report` to the clipboard. Returns false when every path is blocked,
 * so the caller can say so instead of pretending it worked: WebView2 refuses
 * the async clipboard API outside a user gesture and some WebViews do not
 * implement it at all, hence the execCommand fallback.
 */
export async function copyDiagnostics(report: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(report);
    return true;
  } catch {
    // Fall through to the legacy path.
  }
  try {
    const area = document.createElement("textarea");
    area.value = report;
    area.setAttribute("readonly", "");
    area.style.position = "fixed";
    area.style.top = "-1000px";
    area.style.opacity = "0";
    document.body.appendChild(area);
    area.select();
    const copied = document.execCommand("copy");
    document.body.removeChild(area);
    return copied;
  } catch {
    return false;
  }
}

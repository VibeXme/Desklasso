/** What one second of streaming looked like. Null means not known. */
export interface StreamSample {
  /** Frames per second the host captured. */
  captureFps: number | null;
  receivedFps: number | null;
  /** The best `receivedFps` of the last seconds: what this stream reaches when all is well. */
  usualFps: number | null;
  drawnFps: number | null;
  /** Frames that could not be repaired. */
  lostFrames: number;
  lossPct: number;
  pingMs: number;
  jitterMs: number;
  encodeMs: number | null;
  relayed: boolean;
  /** The second before had network trouble (late, lost or bunched frames). */
  afterNetworkTrouble?: boolean;
}

export interface StreamHealth {
  level: "good" | "fair" | "poor";
  /** Two or three words for the stats bar. */
  label: string;
  /** What is happening. */
  text: string;
  /** What the user can do, if anything. */
  fix: string;
  /** The connection is the cause, so a lower bitrate can help. */
  network?: boolean;
}

const GOOD: StreamHealth = { level: "good", label: "Steady", text: "The stream is steady.", fix: "" };

const short = (have: number, want: number) => want >= 20 && want - have > Math.max(5, want * 0.15);

/** Names the first place frames go missing: host, network, then this device. */
export function diagnose(sample: StreamSample): StreamHealth {
  const { captureFps, receivedFps, usualFps, drawnFps, lostFrames, lossPct, pingMs, jitterMs, encodeMs, relayed, afterNetworkTrouble } = sample;
  // A still screen sends few frames, and a 144 Hz monitor captures more than the stream sends.
  const expected = captureFps !== null && usualFps !== null ? Math.min(captureFps, usualFps) : null;
  const networkFix = relayed
    ? "This session goes through a relay, which adds delay. A direct connection or a lower bitrate helps."
    : "Use 5 GHz Wi-Fi or a cable, move closer to the router, or lower the bitrate.";
  // Slow encoding alone is fine (an idle GPU clocks down); it has to fill the time and cost frames.
  const hostBusy = encodeMs !== null && receivedFps !== null && receivedFps < 55 && (
    (encodeMs * receivedFps >= 900 && (captureFps === null || short(receivedFps, captureFps)))
    // 50 ms a frame caps the stream under 20 FPS whatever else is going on.
    || (encodeMs >= 50 && receivedFps > 0 && receivedFps < 20));

  if (receivedFps === 0 && expected !== null && expected >= 20) {
    return { level: "poor", label: "No data", text: "Nothing is arriving from the host.", fix: "Check the Wi-Fi or mobile signal on both devices. If this keeps happening, lower the bitrate.", network: true };
  }
  if (hostBusy) {
    return { level: "poor", label: "Host is busy", text: `The host PC needs ${encodeMs.toFixed(0)} ms to encode each frame, which is too slow for this frame rate.`, fix: "Limit the game’s FPS, or lower the resolution on the host." };
  }
  const missing = expected !== null && receivedFps !== null && short(receivedFps, expected);
  if (missing || lostFrames > 0) {
    // Even one lost frame freezes the picture until the next full one.
    const trouble = { level: "poor", fix: networkFix, network: true } as const;
    if (lossPct >= 2) return { ...trouble, label: "Packet loss", text: `${lossPct.toFixed(0)}% of packets were lost on the way, and some frames couldn’t be repaired.` };
    if (jitterMs >= 12) return { ...trouble, label: "Unstable network", text: "Frames arrived in bursts because the network delay keeps changing." };
    return { ...trouble, label: "Late frames", text: "Some frames arrived late or incomplete." };
  }
  if (receivedFps !== null && drawnFps !== null && expected !== null && short(drawnFps, Math.min(receivedFps, expected))) {
    // Frames that arrive bunched after a network hiccup are skipped to catch up, so fewer are
    // drawn than arrived. That is the network, not this device.
    if (afterNetworkTrouble || jitterMs >= 12) {
      return { level: "fair", label: "Catching up", text: "Frames bunched up by the network were skipped so the picture stays current.", fix: networkFix, network: true };
    }
    return { level: "poor", label: "This device is slow", text: "Frames arrive on time, but this device can’t show them all.", fix: "Close other apps, or lower the resolution or frame rate." };
  }
  if (lossPct >= 2) return { level: "fair", label: "Packet loss", text: `${lossPct.toFixed(0)}% of packets are lost, but Desklasso is repairing them.`, fix: networkFix };
  // Every frame got here on time, so a swinging ping is not a problem with the picture yet.
  // A busy host answers packets late too, which looks the same from here.
  if (jitterMs >= 12) {
    const busyHost = encodeMs !== null && receivedFps !== null && receivedFps > 0 && encodeMs * receivedFps >= 400;
    return {
      level: "fair",
      label: "Uneven ping",
      text: jitterMs >= 30 ? "The ping goes up and down a lot, but frames still arrive on time." : "The network delay varies a little.",
      fix: busyHost ? "The host PC is busy encoding, which can delay its replies. Lower the resolution or frame rate on the host if the picture starts to stutter." : networkFix,
    };
  }
  if (pingMs >= 80) return { level: "fair", label: "High ping", text: "The picture is fine, but controls will feel delayed.", fix: relayed ? networkFix : "The distance to the host or its connection sets this." };
  return GOOD;
}

/** The whole session in numbers, for the copied diagnostics. */
export interface SessionTotals { seconds: number; stretches: number; longest: number; run: number; causes: Record<string, number>; pingSum: number; pingMax: number; jitterMax: number; lossMax: number; lossSeconds: number }
export const NEW_SESSION: SessionTotals = { seconds: 0, stretches: 0, longest: 0, run: 0, causes: {}, pingSum: 0, pingMax: 0, jitterMax: 0, lossMax: 0, lossSeconds: 0 };

/** Adds one watched second. Only seconds that hurt the picture ("poor") count as trouble. */
export function addSecond(total: SessionTotals, health: StreamHealth, { pingMs, jitterMs, lossPct }: Pick<StreamSample, "pingMs" | "jitterMs" | "lossPct">): SessionTotals {
  const bad = health.level === "poor";
  const run = bad ? total.run + 1 : 0;
  return {
    seconds: total.seconds + 1,
    stretches: total.stretches + (run === 1 ? 1 : 0),
    longest: Math.max(total.longest, run),
    run,
    causes: bad ? { ...total.causes, [health.label]: (total.causes[health.label] ?? 0) + 1 } : total.causes,
    pingSum: total.pingSum + pingMs,
    pingMax: Math.max(total.pingMax, pingMs),
    jitterMax: Math.max(total.jitterMax, jitterMs),
    lossMax: Math.max(total.lossMax, lossPct),
    lossSeconds: total.lossSeconds + (lossPct >= 2 ? 1 : 0),
  };
}

export function sessionReport(total: SessionTotals): string {
  if (!total.seconds) return "  nothing measured yet";
  const bad = Object.values(total.causes).reduce((sum, seconds) => sum + seconds, 0);
  const causes = Object.entries(total.causes).sort((a, b) => b[1] - a[1]).map(([label, seconds]) => `${label} ${seconds} s`);
  return [
    `  watched    ${Math.floor(total.seconds / 60)} min ${total.seconds % 60} s, ${(100 * (1 - bad / total.seconds)).toFixed(1)} % without trouble`,
    `  trouble    ${(total.stretches * 60 / total.seconds).toFixed(1)} times a minute, longest ${total.longest} s`,
    `  causes     ${causes.join(", ") || "none"}`,
    `  ping       ${Math.round(total.pingSum / total.seconds)} ms average, ${Math.round(total.pingMax)} ms at worst`,
    `  jitter     ${Math.round(total.jitterMax)} ms at worst`,
    `  loss       ${total.lossSeconds} s with 2 % or more, ${total.lossMax.toFixed(1)} % at worst`,
  ].join("\n");
}

/** One stretch of trouble, shown under "Recent problems". */
export interface HealthEvent { at: Date; label: string; text: string; seconds: number }

/** Adds a bad second to the history; the same problem within 5 s extends the last entry. */
export function recordProblem(events: readonly HealthEvent[], health: StreamHealth, now: Date): readonly HealthEvent[] {
  if (health.level !== "poor") return events;
  const [last, ...rest] = events;
  if (last && last.label === health.label && now.getTime() - last.at.getTime() <= (last.seconds + 5) * 1000) {
    return [{ ...last, seconds: Math.max(last.seconds, Math.round((now.getTime() - last.at.getTime()) / 1000) + 1) }, ...rest];
  }
  return [{ at: now, label: health.label, text: health.text, seconds: 1 }, ...events].slice(0, 20);
}

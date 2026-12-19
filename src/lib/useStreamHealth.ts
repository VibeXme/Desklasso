import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { addSecond, diagnose, NEW_SESSION, recordProblem, type HealthEvent, type StreamHealth, type StreamSample } from "./streamHealth";

export interface StreamReading {
  captureFps: number | null;
  /** Totals since the session started. */
  framesReceived: number;
  framesLost: number;
  lossPct: number;
  pingMs: number;
  jitterMs: number;
  encodeMs: number | null;
  relayed: boolean;
  /** FPS drawn by the WebView player; null when native video draws. */
  webFps: number | null;
}

const RANK = { good: 0, fair: 1, poor: 2 };

/** Checks the stream once a second. `active`: a picture is on screen and should be moving. */
export function useStreamHealth(active: boolean, reading: StreamReading) {
  const latest = useRef(reading);
  // The frame count comes in reports every 200 ms. Timed by this page's clock, a second that
  // caught 4 reports instead of 5 read 20% short and showed up as late frames, so the count is
  // timed by when its reports arrived.
  const counted = useRef({ frames: reading.framesReceived, at: performance.now() });
  if (reading.framesReceived !== latest.current.framesReceived) {
    counted.current = { frames: reading.framesReceived, at: performance.now() };
  }
  latest.current = reading;
  const [fps, setFps] = useState<number | null>(null);
  const [health, setHealth] = useState<StreamHealth | null>(null);
  // Read only when diagnostics are copied, so it draws nothing.
  const session = useRef(NEW_SESSION);
  const [events, setEvents] = useState<readonly HealthEvent[]>([]);

  useEffect(() => {
    if (!active) return;
    // Native FPS arrives every 200 ms, too short a window to judge on its own.
    let drawn: number[] = [];
    const hardware = listen<{ fps: number }>("vmax://hardware-telemetry", ({ payload }) => { drawn.push(payload.fps); });
    let previous = { at: performance.now(), lost: latest.current.framesLost };
    let previousCount = counted.current;
    let received: number[] = [];
    let pending: StreamSample | null = null;
    let calm = 0;
    let shown: StreamHealth | null = null;
    let networkTrouble = false;
    const timer = window.setInterval(() => {
      const now = latest.current;
      const at = performance.now();
      const seconds = (at - previous.at) / 1000;
      const count = counted.current;
      const countSeconds = (count.at - previousCount.at) / 1000;
      // No new report means no new frames; then the page's own clock is all there is.
      const receivedFps = Math.max(0, count.frames - previousCount.frames) / (countSeconds > 0.5 ? countSeconds : seconds);
      previousCount = count;
      const lostFrames = Math.max(0, now.framesLost - previous.lost);
      const nativeFps = drawn.length ? drawn.reduce((sum, value) => sum + value, 0) / drawn.length : null;
      const drawnFps = now.webFps ?? nativeFps;
      drawn = [];
      previous = { at, lost: now.framesLost };
      setFps(drawnFps === null ? null : Math.round(drawnFps));
      // A hidden window pauses timers and drawing, so that stretch says nothing about the stream.
      if (document.hidden || seconds > 3) { pending = null; return; }
      if (receivedFps > 0) received = [...received.slice(-9), receivedFps];

      // The host's capture count arrives up to a second late: judge each second with the next one's.
      const judged = pending;
      pending = {
        captureFps: now.captureFps,
        receivedFps,
        usualFps: received.length >= 3 ? Math.max(...received) : null,
        drawnFps,
        lostFrames,
        lossPct: now.lossPct,
        pingMs: now.pingMs,
        jitterMs: now.jitterMs,
        encodeMs: now.encodeMs,
        relayed: now.relayed,
      };
      if (!judged) return;
      if (judged.captureFps !== null && now.captureFps !== null) judged.captureFps = Math.min(judged.captureFps, now.captureFps);
      const next = diagnose({ ...judged, afterNetworkTrouble: networkTrouble });
      networkTrouble = next.level === "poor" && next.network === true;
      session.current = addSecond(session.current, next, judged.pingMs);
      setEvents((current) => recordProblem(current, next, new Date()));
      // Bad news shows at once; better news has to last 3 s, so the label doesn't flicker.
      calm = shown && RANK[next.level] < RANK[shown.level] ? calm + 1 : 0;
      if (calm === 0 || calm >= 3) {
        calm = 0;
        shown = next;
        setHealth(next);
      }
    }, 1000);
    return () => {
      window.clearInterval(timer);
      void hardware.then((off) => off()).catch(() => {});
      setHealth(null);
    };
  }, [active]);

  return { fps, health, events, session };
}

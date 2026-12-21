import { useEffect, useRef, type PointerEvent as ReactPointerEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { StreamPoint } from "./useDesktopTouch";

const SEND_MS = 33;
/** The most points one message may carry. */
const MAX_POINTS = 64;

/** Lies over the stream while drawing: strokes go to the host's screen instead of clicks. */
export function DrawLayer({ map, onError }: { map: (x: number, y: number) => StreamPoint | null; onError: (error: unknown) => void }) {
  const lines = useRef(new Map<number, { line: number; points: [number, number][] }>());
  const failed = useRef(onError);
  failed.current = onError;

  const send = useRef((line: number, points: [number, number][]) => {
    for (let at = 0; at < points.length; at += MAX_POINTS) {
      void invoke("send_drawing", { line, points: points.slice(at, at + MAX_POINTS) }).catch((error) => failed.current(error));
    }
  }).current;

  useEffect(() => {
    // The host opens its window now, so the first line isn't missed.
    void invoke("send_drawing", { line: 0, points: [] }).catch((error) => failed.current(error));
    const timer = window.setInterval(() => {
      for (const { line, points } of lines.current.values()) send(line, points.splice(0));
    }, SEND_MS);
    return () => window.clearInterval(timer);
  }, [send]);

  const add = (event: ReactPointerEvent) => {
    const drawn = lines.current.get(event.pointerId);
    if (!drawn) return;
    const samples = event.nativeEvent.getCoalescedEvents?.() ?? [];
    for (const { clientX, clientY } of samples.length ? samples : [event]) {
      const at = map(clientX, clientY);
      if (at) drawn.points.push([Math.round(at.xNorm * 65535), Math.round(at.yNorm * 65535)]);
    }
  };
  const end = (event: ReactPointerEvent) => {
    const drawn = lines.current.get(event.pointerId);
    lines.current.delete(event.pointerId);
    if (drawn) send(drawn.line, drawn.points);
  };

  return (
    <div className="absolute inset-0 z-10 cursor-crosshair touch-none" aria-label="Draw on the host's screen"
      onPointerDown={(event) => {
        event.preventDefault();
        event.currentTarget.setPointerCapture(event.pointerId);
        lines.current.set(event.pointerId, { line: crypto.getRandomValues(new Uint32Array(1))[0], points: [] });
        add(event);
      }}
      onPointerMove={add}
      onPointerUp={end}
      onPointerCancel={end}
      onContextMenu={(event) => event.preventDefault()}
    />
  );
}

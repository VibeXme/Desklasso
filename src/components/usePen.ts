import { useEffect, useRef, type PointerEvent as ReactPointerEvent } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { RemoteInputPayload } from "../types";
import type { StreamPoint } from "./useDesktopTouch";

type PenInput = Extract<RemoteInputPayload, { kind: "pen" }>;
const [IN_RANGE, CONTACT, BARREL, ERASER] = [1, 2, 4, 8];
/** Windows lifts a pen it hears nothing from, also one that just rests on the screen. */
const REPEAT_MS = 50;
/** Behind by this many samples, a line may lose some of its detail but not its ends. */
const MAX_WAITING = 64;

/**
 * A pen with its pressure, tilt and buttons, for hosts that take one. `take` is true when it
 * handled the event; everything else stays a mouse.
 */
export function usePen(enabled: boolean, map: (x: number, y: number) => StreamPoint | null) {
  const waiting = useRef<PenInput[]>([]);
  const sending = useRef(false);
  const last = useRef<PenInput | null>(null);
  const sentAt = useRef(0);

  const flush = useRef(async () => {
    if (sending.current) return;
    sending.current = true;
    try {
      // One at a time: calls made together may arrive in another order.
      for (let next = waiting.current.shift(); next; next = waiting.current.shift()) {
        await invoke("send_input_event", { input: next }).catch(() => {});
      }
    } finally {
      sending.current = false;
    }
  }).current;

  const send = useRef((input: PenInput) => {
    const queue = waiting.current;
    if (queue.length >= MAX_WAITING && queue[queue.length - 1].state === input.state) queue.pop();
    queue.push(input);
    last.current = input.state ? input : null;
    sentAt.current = performance.now();
    void flush();
  }).current;

  useEffect(() => {
    if (!enabled) return;
    const timer = window.setInterval(() => {
      const resting = last.current;
      if (resting && resting.state & CONTACT && performance.now() - sentAt.current >= REPEAT_MS) send(resting);
    }, REPEAT_MS);
    return () => {
      window.clearInterval(timer);
      if (last.current) send({ ...last.current, pressure: 0, state: 0 });
    };
  }, [enabled, send]);

  return {
    take(event: ReactPointerEvent<HTMLCanvasElement>): boolean {
      if (!enabled || event.pointerType !== "pen") return false;
      if (event.type === "pointerdown") {
        // Also stops the mouse clicks browsers make up for a pen.
        event.preventDefault();
        event.currentTarget.focus({ preventScroll: true });
        event.currentTarget.setPointerCapture(event.pointerId);
      }
      const gone = event.type === "pointerleave" || event.type === "pointercancel";
      const samples = event.type === "pointermove" ? event.nativeEvent.getCoalescedEvents?.() ?? [] : [];
      for (const sample of samples.length ? samples : [event.nativeEvent]) {
        const at = map(sample.clientX, sample.clientY);
        if (!at) continue;
        const eraser = (sample.buttons & 32) !== 0;
        const barrel = (sample.buttons & 2) !== 0;
        const down = !gone && (eraser || (sample.buttons & 1) !== 0 || (barrel && sample.pressure > 0));
        send({
          kind: "pen", ...at,
          pressure: down ? Math.round(Math.min(1, sample.pressure) * 1024) : 0,
          tiltX: Math.round(sample.tiltX || 0), tiltY: Math.round(sample.tiltY || 0),
          state: gone ? 0 : IN_RANGE | (down ? CONTACT : 0) | (barrel ? BARREL : 0) | (eraser ? ERASER : 0),
        });
      }
      return true;
    },
  };
}

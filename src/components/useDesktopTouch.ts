import { useEffect, useRef, type PointerEvent } from "react";
import type { RemoteInputPayload, TouchAction } from "../types";
import { NO_GESTURE, PINCH_STEP, twoFingerStep, type TwoFingers } from "../lib/touchGestures";

export type StreamPoint = { xNorm: number; yNorm: number };
type Touch = StreamPoint & { x: number; y: number };

const DRAG_THRESHOLD = 6;
const RIGHT_CLICK_DELAY = 500;
const DOUBLE_TAP_DELAY = 300;
// Games poll the mouse once a frame and miss a press and release sent together.
const CLICK_MS = 40;
const RELATIVE_SPEED = 1.5;
const TRACKPAD_SPEED = 1.33;
/** Three fingers that stay down longer were not a tap. */
const THREE_TAP_MS = 400;
const CTRL = 0x1d;
const WHEEL_STEP = 120;

/** Finger pixels to picture fractions, the same speed in both directions on any screen or host shape. */
function trackpadStep(canvas: HTMLCanvasElement, dx: number, dy: number) {
  const { width, height } = canvas.getBoundingClientRect();
  const fit = Math.min(width / canvas.width, height / canvas.height);
  return Number.isFinite(fit) && fit > 0
    ? { x: (dx * TRACKPAD_SPEED) / (canvas.width * fit), y: (dy * TRACKPAD_SPEED) / (canvas.height * fit) }
    : { x: 0, y: 0 };
}

export function useDesktopTouch(
  enabled: boolean,
  mode: "trackpad" | "direct",
  locate: (canvas: HTMLCanvasElement, x: number, y: number, clamp?: boolean) => StreamPoint | null,
  dispatch: (input: RemoteInputPayload) => void,
  nextTapId: () => number,
  cancelFocus: () => void,
  /** True while the host needs mouse movement instead of positions (games, mouse lock). */
  isRelative: () => boolean,
) {
  const touches = useRef(new Map<number, Touch>());
  const start = useRef<Touch | null>(null);
  const drag = useRef<StreamPoint | null>(null);
  const scrolling = useRef(false);
  const gesture = useRef<TwoFingers>(NO_GESTURE);
  const pinch = useRef(0);
  /** When the third finger came down; 0 once it can no longer be a tap. */
  const threeDown = useRef(0);
  const scrollX = useRef(0);
  const scrollY = useRef(0);
  const hold = useRef<number | undefined>(undefined);
  const frame = useRef<number | undefined>(undefined);
  const cursor = useRef<StreamPoint>({ xNorm: 0.5, yNorm: 0.5 });
  const lastTap = useRef(0);
  const moved = useRef(false);
  const dragGesture = useRef(false);
  const cursorMotion = useRef(false);
  const relativeX = useRef(0);
  const relativeY = useRef(0);

  const relative = () => mode === "trackpad" && isRelative();

  const send = (point: StreamPoint, action: TouchAction, tapId = 0) => {
    if (!relative()) {
      dispatch({ kind: "touch_pointer", xNorm: point.xNorm, yNorm: point.yNorm, action, tapId });
      return;
    }
    const button = action === "context" ? 2 : 0;
    if (action !== "up") dispatch({ kind: "mouse_button", button, pressed: true });
    if (action === "up") dispatch({ kind: "mouse_button", button, pressed: false });
    else if (action !== "down") {
      window.setTimeout(() => dispatch({ kind: "mouse_button", button, pressed: false }), CLICK_MS);
    }
  };

  useEffect(() => {
    const cancel = () => {
      window.clearTimeout(hold.current);
      if (frame.current !== undefined) window.cancelAnimationFrame(frame.current);
      frame.current = undefined;
      if (drag.current) {
        dispatch({ kind: "touch_pointer", ...drag.current, action: "up", tapId: 0 });
      }
      drag.current = null;
      start.current = null;
      touches.current.clear();
      scrolling.current = false;
      scrollX.current = 0;
      scrollY.current = 0;
      threeDown.current = 0;
      lastTap.current = 0;
      cursorMotion.current = false;
      relativeX.current = 0;
      relativeY.current = 0;
    };
    window.addEventListener("blur", cancel);
    window.addEventListener("resize", cancel);
    return () => {
      window.removeEventListener("blur", cancel);
      window.removeEventListener("resize", cancel);
      cancel();
    };
  }, [enabled, mode, dispatch]);

  const down = (event: PointerEvent<HTMLCanvasElement>) => {
    if (!enabled || touches.current.size >= 3) return;
    const point = mode === "trackpad" ? cursor.current : locate(event.currentTarget, event.clientX, event.clientY);
    if (!point) return;
    event.preventDefault();
    event.currentTarget.setPointerCapture(event.pointerId);
    cancelFocus();
    const touch = { ...point, x: event.clientX, y: event.clientY };
    touches.current.set(event.pointerId, touch);
    if (touches.current.size === 3) {
      // Two fingers that already scroll or zoom are not the start of a tap.
      threeDown.current = scrolling.current && !gesture.current.kind ? performance.now() : 0;
      return;
    }
    if (touches.current.size === 2) {
      gesture.current = NO_GESTURE;
      pinch.current = 0;
      window.clearTimeout(hold.current);
      if (drag.current) send(drag.current, "up");
      drag.current = null;
      start.current = null;
      scrolling.current = true;
      if (mode === "direct") dispatch({ kind: "mouse_move_abs", ...point });
      return;
    }
    moved.current = false;
    dragGesture.current = mode === "direct" || performance.now() - lastTap.current < DOUBLE_TAP_DELAY && lastTap.current > 0;
    start.current = touch;
    hold.current = window.setTimeout(() => {
      if (start.current && !drag.current) {
        send(start.current, "context");
        start.current = null;
      }
    }, RIGHT_CLICK_DELAY);
  };

  const move = (event: PointerEvent<HTMLCanvasElement>) => {
    const previous = touches.current.get(event.pointerId);
    if (!enabled || !previous) return;
    const point = mode === "trackpad" ? cursor.current : locate(event.currentTarget, event.clientX, event.clientY, true);
    if (!point) return;
    const touch = { ...point, x: event.clientX, y: event.clientY };
    touches.current.set(event.pointerId, touch);

    if (scrolling.current && touches.current.size === 2) {
      const other = [...touches.current].find(([id]) => id !== event.pointerId)?.[1];
      const apart = (finger: Touch) => other ? Math.hypot(finger.x - other.x, finger.y - other.y) : 0;
      const spread = apart(touch) - apart(previous);
      gesture.current = twoFingerStep(gesture.current, touch.x - previous.x, touch.y - previous.y, spread);
      if (gesture.current.kind === "pinch") {
        pinch.current += spread;
        const steps = Math.trunc(pinch.current / PINCH_STEP);
        if (steps) {
          pinch.current -= steps * PINCH_STEP;
          // What a laptop's own trackpad sends for a pinch.
          dispatch({ kind: "key", scanCode: CTRL, pressed: true, modifiers: 0 });
          dispatch({ kind: "mouse_wheel", deltaX: 0, deltaY: -steps * WHEEL_STEP });
          dispatch({ kind: "key", scanCode: CTRL, pressed: false, modifiers: 0 });
        }
        return;
      }
      if (!gesture.current.kind) return;
      scrollX.current -= (touch.x - previous.x) * 1.5;
      scrollY.current -= (touch.y - previous.y) * 1.5;
    } else if (mode === "trackpad" && !scrolling.current && !dragGesture.current) {
      const clamp = (value: number) => Math.max(0, Math.min(1, value));
      if (start.current && Math.hypot(touch.x - start.current.x, touch.y - start.current.y) < DRAG_THRESHOLD) return;
      const origin = start.current ?? previous;
      window.clearTimeout(hold.current);
      moved.current = true;
      start.current = null;
      if (relative()) {
        relativeX.current += (touch.x - origin.x) * RELATIVE_SPEED;
        relativeY.current += (touch.y - origin.y) * RELATIVE_SPEED;
      } else {
        const step = trackpadStep(event.currentTarget, touch.x - origin.x, touch.y - origin.y);
        cursor.current = { xNorm: clamp(cursor.current.xNorm + step.x), yNorm: clamp(cursor.current.yNorm + step.y) };
      }
      cursorMotion.current = !relative();
    } else if (start.current || drag.current) {
      if (start.current && !drag.current) {
        if (Math.hypot(touch.x - start.current.x, touch.y - start.current.y) < DRAG_THRESHOLD) return;
        window.clearTimeout(hold.current);
        send(start.current, "down");
        start.current = null;
      }
      if (mode === "trackpad") {
        const step = trackpadStep(event.currentTarget, touch.x - previous.x, touch.y - previous.y);
        cursor.current = {
          xNorm: Math.max(0, Math.min(1, point.xNorm + step.x)),
          yNorm: Math.max(0, Math.min(1, point.yNorm + step.y)),
        };
        drag.current = cursor.current;
        if (relative()) {
          relativeX.current += (touch.x - previous.x) * RELATIVE_SPEED;
          relativeY.current += (touch.y - previous.y) * RELATIVE_SPEED;
        }
      } else {
        drag.current = point;
      }
    } else {
      return;
    }

    if (frame.current !== undefined) return;
    frame.current = window.requestAnimationFrame(() => {
      frame.current = undefined;
      const dx = Math.trunc(relativeX.current);
      const dy = Math.trunc(relativeY.current);
      if (dx || dy) {
        relativeX.current -= dx;
        relativeY.current -= dy;
        dispatch({ kind: "mouse_move_rel", dx, dy });
      }
      if (drag.current && !relative()) send(drag.current, "drag");
      if (cursorMotion.current) {
        cursorMotion.current = false;
        dispatch({ kind: "mouse_move_abs", ...cursor.current });
      }
      const deltaX = Math.trunc(scrollX.current);
      const deltaY = Math.trunc(scrollY.current);
      if (deltaX || deltaY) {
        scrollX.current -= deltaX;
        scrollY.current -= deltaY;
        dispatch({ kind: "mouse_wheel", deltaX, deltaY });
      }
    });
  };

  const end = (event: PointerEvent<HTMLCanvasElement>, cancelled = false) => {
    const previous = touches.current.get(event.pointerId);
    if (!previous) return;
    touches.current.delete(event.pointerId);
    window.clearTimeout(hold.current);
    if (scrolling.current) {
      if (cancelled) threeDown.current = 0;
      if (touches.current.size === 0 && threeDown.current) {
        if (performance.now() - threeDown.current < THREE_TAP_MS) send(previous, "context");
        threeDown.current = 0;
      }
      if (touches.current.size === 0) scrolling.current = false;
      return;
    }
    const point = mode === "trackpad" ? cursor.current : locate(event.currentTarget, event.clientX, event.clientY, true) ?? previous;
    if (drag.current) {
      send(cancelled ? drag.current : point, "up");
    } else if (start.current && !moved.current && !cancelled) {
      send(point, "tap", nextTapId());
      lastTap.current = performance.now();
    }
    drag.current = null;
    start.current = null;
  };

  return { down, move, end };
}

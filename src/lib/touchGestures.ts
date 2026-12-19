export interface TwoFingers { pan: number; spread: number; kind: "scroll" | "pinch" | null }
export const NO_GESTURE: TwoFingers = { pan: 0, spread: 0, kind: null };

/** Fingers are never quite parallel, so a gesture needs this many pixels to show what it is. */
const DECIDE = 14;
/** Pixels between the fingers for one zoom step of the host. */
export const PINCH_STEP = 36;

/** One finger moved by `dx`, `dy`; `spread` is how much further apart the two are now. */
export function twoFingerStep(before: TwoFingers, dx: number, dy: number, spread: number): TwoFingers {
  if (before.kind) return before;
  // Two fingers going the same way keep their distance; a pinch changes it as far as they move.
  const next = { pan: before.pan + Math.hypot(dx, dy), spread: before.spread + spread, kind: null };
  if (next.pan < DECIDE) return next;
  return { ...next, kind: Math.abs(next.spread) > next.pan * 0.6 ? "pinch" : "scroll" };
}

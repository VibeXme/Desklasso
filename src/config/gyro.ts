import type { Point } from "./touchController";

export type GyroMode = "off" | "aim" | "always";
/** Turn speed in degrees per second. */
export type TurnRate = { x: number; y: number; z: number };

/** Slower than this is a hand holding still, or sensor drift. */
const STILL = 1.2;
/** Degrees per second for a full stick at 100% sensitivity. */
const FULL_TURN = 150;
/** Games ignore small stick movements, so the smallest turn starts here. */
const GAME_DEAD_ZONE = 0.16;

/**
 * Where turning the phone puts the right stick. `angle` is `screen.orientation.angle`: the
 * sensor's axes belong to the phone held upright, the game's to the screen as it is held now.
 */
export function gyroStick(rate: TurnRate, angle: number, sensitivity: number): Point {
  const turn = (angle * Math.PI) / 180;
  const aroundRight = rate.x * Math.cos(turn) - rate.y * Math.sin(turn);
  const aroundUp = rate.x * Math.sin(turn) + rate.y * Math.cos(turn);
  // Turning right is negative around the up axis; stick up is negative on the screen.
  const [x, y] = [-aroundUp, -aroundRight];
  const speed = Math.hypot(x, y);
  if (!(speed > STILL)) return [0, 0];
  const push = Math.min(1, GAME_DEAD_ZONE + (speed / FULL_TURN) * (sensitivity / 100));
  return [(x / speed) * push, (y / speed) * push];
}

/** The thumb and the phone together, never more than a full stick. */
export function addSticks(a: Point, b: Point): Point {
  const [x, y] = [a[0] + b[0], a[1] + b[1]];
  const length = Math.hypot(x, y);
  return length > 1 ? [x / length, y / length] : [x, y];
}

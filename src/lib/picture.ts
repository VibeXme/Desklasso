/** Where the stream's picture goes on the screen: turned, or cut up over several monitors. */

import { isAllScreens, type HostScreens } from "./hostScreens.ts";

/** Left, top, right and bottom. */
export type Edges = [number, number, number, number];

export interface Piece {
  /** Part of the stream's picture, from 0 to 1. */
  from: Edges;
  /** Where it goes. */
  to: Edges;
  /** Quarter turns clockwise. */
  turn: number;
}

export interface Point { xNorm: number; yNorm: number }

/** The biggest area of this shape in the middle of `box`. */
export function fit([left, top, right, bottom]: Edges, aspect: number): Edges {
  const width = Math.min(right - left, (bottom - top) * aspect);
  const height = width / aspect;
  const x = (left + right - width) / 2;
  const y = (top + bottom - height) / 2;
  return [x, y, x + width, y + height];
}

/** The point of the picture under a point of the turned picture. */
export function unturn({ xNorm: x, yNorm: y }: Point, turn: number): Point {
  switch (((turn % 4) + 4) % 4) {
    case 1: return { xNorm: y, yNorm: 1 - x };
    case 2: return { xNorm: 1 - x, yNorm: 1 - y };
    case 3: return { xNorm: 1 - y, yNorm: x };
    default: return { xNorm: x, yNorm: y };
  }
}

/** Mouse movement over a turned picture, as movement on the host's screen. */
export function unturnMotion(dx: number, dy: number, turn: number): [number, number] {
  switch (((turn % 4) + 4) % 4) {
    case 1: return [dy, -dx];
    case 2: return [-dx, -dy];
    case 3: return [-dy, dx];
    default: return [dx, dy];
  }
}

const distance = (value: number, low: number, high: number) => Math.max(low - value, 0, value - high);

/** The point of the picture at a place on the screen. Between pieces the nearest one counts. */
export function pointIn(pieces: readonly Piece[], x: number, y: number, clamp: boolean): Point | null {
  let best: Piece | null = null;
  let least = Infinity;
  for (const piece of pieces) {
    const away = distance(x, piece.to[0], piece.to[2]) + distance(y, piece.to[1], piece.to[3]);
    if (away < least) [best, least] = [piece, away];
  }
  if (!best || (!clamp && least > 0)) return null;
  const share = (value: number, low: number, high: number) => Math.min(1, Math.max(0, (value - low) / (high - low)));
  const inside = unturn({ xNorm: share(x, best.to[0], best.to[2]), yNorm: share(y, best.to[1], best.to[3]) }, best.turn);
  const [left, top, right, bottom] = best.from;
  return { xNorm: left + (right - left) * inside.xNorm, yNorm: top + (bottom - top) * inside.yNorm };
}

/**
 * Each of the host's screens on a monitor of its own: main on main, then the others in order.
 * Null unless the stream shows all of the host's screens and there are two monitors for them.
 */
export function onePerMonitor(menu: HostScreens | null, monitors: readonly Edges[]): Piece[] | null {
  if (!menu || !isAllScreens(menu) || monitors.length < 2) return null;
  const { displays } = menu;
  const left = Math.min(...displays.map((screen) => screen.x ?? 0));
  const top = Math.min(...displays.map((screen) => screen.y ?? 0));
  const width = Math.max(...displays.map((screen) => (screen.x ?? 0) + screen.width)) - left;
  const height = Math.max(...displays.map((screen) => (screen.y ?? 0) + screen.height)) - top;
  return displays.slice(0, monitors.length).map((screen, index) => {
    const x = (screen.x ?? 0) - left;
    const y = (screen.y ?? 0) - top;
    return {
      from: [x / width, y / height, (x + screen.width) / width, (y + screen.height) / height],
      to: fit(monitors[index], screen.width / screen.height),
      turn: 0,
    };
  });
}

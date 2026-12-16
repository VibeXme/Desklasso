// Game mouse for the stream: the mouse's own movement, with no acceleration.

/** "raw": the WebView reads the mouse itself. "system": the OS cursor's movement, with its acceleration. */
export type LockKind = "raw" | "system";

type Lockable = {
  requestPointerLock(options?: { unadjustedMovement?: boolean }): Promise<void> | void;
};

/**
 * Locks the pointer to `element`, asking for unadjusted movement first so Windows'
 * "Enhance pointer precision" and pointer speed never reach the game. Falls back to
 * an ordinary lock where the WebView cannot read the mouse directly (Linux WebKitGTK).
 */
export async function lockPointer(element: Lockable): Promise<LockKind> {
  let request: Promise<void> | void;
  try {
    request = element.requestPointerLock({ unadjustedMovement: true });
  } catch (error) {
    request = Promise.reject(error);
  }
  // An older WebView ignores the options and returns nothing: that lock is the system one.
  if (!request || typeof (request as Promise<void>).then !== "function") return "system";
  try {
    await request;
    return "raw";
  } catch (error) {
    if ((error as { name?: string } | null)?.name !== "NotSupportedError") throw error;
  }
  await Promise.resolve(element.requestPointerLock());
  return "system";
}

/**
 * Adds up mouse movement and hands it out in whole counts. Fractions are kept for the
 * next event instead of rounded away, so slow movement is not lost and fast movement is
 * not exaggerated: the host moves exactly as far as the hand did.
 */
export class RelativeMotion {
  private x = 0;
  private y = 0;
  /** Counts per reported unit: 1 for raw movement, the screen's scale for CSS pixels. */
  scale = 1;

  add(movementX: number, movementY: number) {
    if (Number.isFinite(movementX)) this.x += movementX * this.scale;
    if (Number.isFinite(movementY)) this.y += movementY * this.scale;
  }

  /** The whole counts gathered so far, or null when there is nothing to send yet. */
  take(): { dx: number; dy: number } | null {
    const dx = Math.trunc(this.x);
    const dy = Math.trunc(this.y);
    if (dx === 0 && dy === 0) return null;
    this.x -= dx;
    this.y -= dy;
    return { dx, dy };
  }

  reset() {
    this.x = 0;
    this.y = 0;
  }
}

/** Raw movement arrives in mouse counts; the system lock reports CSS pixels, so scale those back to screen pixels. */
export function countsPerUnit(kind: LockKind, devicePixelRatio: number) {
  if (kind === "raw") return 1;
  return Number.isFinite(devicePixelRatio) && devicePixelRatio > 0 ? devicePixelRatio : 1;
}

/**
 * Sends motion as soon as it happens, one call at a time. Movement that arrives while a
 * call is still on its way is added up and goes in the next call, so nothing waits for
 * a timer and nothing is sent out of order.
 */
export class MotionSender<T> {
  private running: Promise<void> | null = null;
  private pending: T | null = null;

  private readonly send: (input: T) => Promise<unknown>;
  private readonly merge: (queued: T, next: T) => T;

  constructor(send: (input: T) => Promise<unknown>, merge: (queued: T, next: T) => T) {
    this.send = send;
    this.merge = merge;
  }

  push(input: T) {
    this.pending = this.pending === null ? input : this.merge(this.pending, input);
    this.running ??= this.pump();
  }

  /** Resolves once everything queued has gone, so a click lands after the movement before it. */
  async flush() {
    while (this.running) await this.running;
    if (this.pending !== null) await (this.running = this.pump());
  }

  clear() {
    this.pending = null;
  }

  private async pump() {
    try {
      while (this.pending !== null) {
        const next = this.pending;
        this.pending = null;
        try {
          await this.send(next);
        } catch {
          // A failed call drops only this movement; the next one still goes.
        }
      }
    } finally {
      this.running = null;
    }
  }
}

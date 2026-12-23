import assert from "node:assert/strict";
import test from "node:test";
import { MotionSender, RelativeMotion, countsPerUnit, lockPointer, readMouseSpeed } from "../src/lib/rawMouse.ts";

test("at 150% scaling every speed moves the host the same distance", () => {
  // Windows at 150% reports one count of movement as 0.667 CSS pixels.
  const send = (countsPerEvent: number, oldRounding: boolean) => {
    const motion = new RelativeMotion();
    motion.scale = countsPerUnit("system", 1.5);
    let sent = 0;
    for (let i = 0; i < 600 / countsPerEvent; i++) {
      const movement = countsPerEvent / 1.5;
      if (oldRounding) {
        sent += Math.round(movement);
      } else {
        motion.add(movement, 0);
        sent += motion.take()?.dx ?? 0;
      }
    }
    return sent;
  };
  // 7.1.1 rounded each event: the same 600-count swipe landed anywhere from 300 to 600.
  assert.deepEqual([1, 2, 3, 4].map((speed) => send(speed, true)), [600, 300, 400, 450]);
  assert.deepEqual([1, 2, 3, 4].map((speed) => send(speed, false)), [600, 600, 600, 600]);
});

test("the same hand movement gives the same total whether slow or fast", () => {
  const total = (steps: number) => {
    const motion = new RelativeMotion();
    motion.scale = countsPerUnit("system", 1.25);
    let x = 0;
    for (let i = 0; i < steps; i++) {
      motion.add(800 / 1.25 / steps, -400 / 1.25 / steps);
      const delta = motion.take();
      if (delta) x += delta.dx;
    }
    return x;
  };
  // 800 counts in 1, 10, 100 or 1000 events.
  for (const steps of [1, 10, 100, 1000]) assert.ok(Math.abs(total(steps) - 800) <= 1, `${steps} steps gave ${total(steps)}`);
});

test("raw movement is passed through one count for one count", () => {
  const motion = new RelativeMotion();
  motion.scale = countsPerUnit("raw", 2);
  motion.add(3, -7);
  assert.deepEqual(motion.take(), { dx: 3, dy: -7 });
  assert.equal(motion.take(), null);
});

test("mouse speed changes the distance, also in single counts", () => {
  const motion = new RelativeMotion();
  motion.speed = readMouseSpeed("25") / 100;
  let x = 0;
  for (let i = 0; i < 400; i++) {
    motion.add(1, 0);
    x += motion.take()?.dx ?? 0;
  }
  assert.equal(x, 100);
  assert.equal(readMouseSpeed(null), 100);
  assert.equal(readMouseSpeed("0"), 100);
});

test("a click waits for the movement before it, not for what follows", async () => {
  const releases: (() => void)[] = [];
  const sent: number[] = [];
  const sender = new MotionSender<number>((value) => {
    sent.push(value);
    return new Promise<void>((resolve) => releases.push(resolve));
  }, (a, b) => a + b);
  const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
  await sender.flush();
  sender.push(1);
  sender.push(2);
  let clicked = false;
  void sender.flush().then(() => { clicked = true; });
  releases[0]();
  await settle();
  assert.equal(clicked, false);
  sender.push(3);
  releases[1]();
  await settle();
  // 3 is still on its way, and the click does not wait for it.
  assert.deepEqual(sent, [1, 2, 3]);
  assert.equal(clicked, true);

  sender.push(4);
  const cleared = sender.flush();
  sender.clear();
  releases[2]();
  await cleared;
  assert.deepEqual(sent, [1, 2, 3]);
});

test("negative fractions carry without drifting", () => {
  const motion = new RelativeMotion();
  let y = 0;
  for (let i = 0; i < 9; i++) {
    motion.add(0, -1 / 3);
    y += motion.take()?.dy ?? 0;
  }
  assert.equal(y, -3);
});

test("the lock asks for raw movement and falls back where the WebView cannot", async () => {
  const calls: unknown[] = [];
  const raw = { requestPointerLock: (options?: object) => { calls.push(options); return Promise.resolve(); } };
  assert.equal(await lockPointer(raw), "raw");
  assert.deepEqual(calls, [{ unadjustedMovement: true }]);

  const webkit = {
    requestPointerLock: (options?: { unadjustedMovement?: boolean }) =>
      options?.unadjustedMovement
        ? Promise.reject(Object.assign(new Error("no"), { name: "NotSupportedError" }))
        : Promise.resolve(),
  };
  assert.equal(await lockPointer(webkit), "system");

  const old = { requestPointerLock: () => undefined };
  assert.equal(await lockPointer(old), "system");

  const refused = { requestPointerLock: () => Promise.reject(Object.assign(new Error("no"), { name: "SecurityError" })) };
  await assert.rejects(lockPointer(refused));
});

test("motion is sent at once, one call at a time, and nothing is lost or reordered", async () => {
  const sent: number[] = [];
  let release: (() => void) | null = null;
  const sender = new MotionSender<number>(
    (value) => {
      sent.push(value);
      return new Promise<void>((resolve) => (release = resolve));
    },
    (a, b) => a + b,
  );
  sender.push(1);
  assert.deepEqual(sent, [1]);
  sender.push(2);
  sender.push(3);
  assert.deepEqual(sent, [1]);
  release!();
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.deepEqual(sent, [1, 5]);
  const flushed = sender.flush();
  release!();
  await flushed;
  assert.equal(sent.reduce((a, b) => a + b, 0), 6);
});

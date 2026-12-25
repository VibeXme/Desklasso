import assert from "node:assert/strict";
import test from "node:test";
import { ALL_SCREENS, parseHostScreens } from "../src/lib/hostScreens.ts";
import { fit, onePerMonitor, pointIn, unturn, unturnMotion } from "../src/lib/picture.ts";

test("a turned picture still gets clicks where they land", () => {
  // Turned once clockwise, the picture's top left corner is at the top right of the screen.
  assert.deepEqual(unturn({ xNorm: 1, yNorm: 0 }, 1), { xNorm: 0, yNorm: 0 });
  assert.deepEqual(unturn({ xNorm: 1, yNorm: 1 }, 1), { xNorm: 1, yNorm: 0 });
  assert.deepEqual(unturn({ xNorm: 0, yNorm: 0 }, 2), { xNorm: 1, yNorm: 1 });
  assert.deepEqual(unturn({ xNorm: 0, yNorm: 1 }, 3), { xNorm: 0, yNorm: 0 });
  for (const turn of [0, 1, 2, 3]) {
    const point = { xNorm: 0.2, yNorm: 0.7 };
    const back = unturn(unturn(point, turn), 4 - turn);
    assert.ok(Math.abs(back.xNorm - 0.2) < 1e-9 && Math.abs(back.yNorm - 0.7) < 1e-9);
    // Movement follows the same turn as positions.
    const moved = unturn({ xNorm: 0.3, yNorm: 0.7 }, turn);
    const from = unturn(point, turn);
    const [dx, dy] = unturnMotion(0.1, 0, turn);
    assert.ok(Math.abs(moved.xNorm - from.xNorm - dx) < 1e-9 && Math.abs(moved.yNorm - from.yNorm - dy) < 1e-9);
  }
});

const menu = parseHostScreens({
  displays: [
    { id: "a", width: 2560, height: 1440, main: true, x: 0, y: 0 },
    { id: "b", width: 1080, height: 1920, x: -1080, y: 240 },
  ],
  current: ALL_SCREENS, can_switch: true, can_combine: true,
});

test("the host's main screen goes on the main monitor, wherever each one stands", () => {
  const pieces = onePerMonitor(menu, [[1920, 0, 3840, 1080], [0, 0, 1920, 1080]]);
  assert.ok(pieces);
  assert.deepEqual(pieces[0].from, [1080 / 3640, 0, 1, 1440 / 2160]);
  assert.deepEqual(pieces[0].to, [1920, 0, 3840, 1080]);
  // The upright one is in the middle of the other monitor.
  assert.deepEqual(pieces[1].to, fit([0, 0, 1920, 1080], 1080 / 1920));
  const middle = pointIn(pieces, 2880, 540, true)!;
  assert.ok(Math.abs(middle.xNorm * 3640 - 1080 - 1280) < 0.01 && Math.abs(middle.yNorm * 2160 - 720) < 0.01);
  // The black bar beside a picture belongs to it, unless only the picture counts.
  assert.equal(pointIn(pieces, 5, 540, false), null);
  assert.equal(pointIn(pieces, 5, 540, true)!.xNorm, 0);
});

test("one monitor, or one host screen, stays one picture", () => {
  assert.equal(onePerMonitor(menu, [[0, 0, 1920, 1080]]), null);
  assert.equal(onePerMonitor(menu && { ...menu, current: "a" }, [[0, 0, 1, 1], [1, 0, 2, 1]]), null);
});

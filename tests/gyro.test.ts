import assert from "node:assert/strict";
import test from "node:test";
import { addSticks, gyroStick } from "../src/config/gyro.ts";

const near = (value: number, wanted: number) => assert.ok(Math.abs(value - wanted) < 1e-9, `${value} is not ${wanted}`);

test("the stick follows the phone however it is held", () => {
  // Upright, turning right: negative around the phone's own up axis.
  const [x, y] = gyroStick({ x: 0, y: -60, z: 0 }, 0, 100);
  assert.ok(x > 0.3);
  near(y, 0);
  // Top edge to the left (angle 90): the screen's up is the phone's right.
  const [left, up] = [gyroStick({ x: -60, y: 0, z: 0 }, 90, 100), gyroStick({ x: 0, y: -60, z: 0 }, 90, 100)];
  assert.ok(left[0] > 0.3);
  near(left[1], 0);
  assert.ok(up[1] < -0.3, "tilting back looks up");
  // The other way round, the same sensor reading turns the other way.
  assert.ok(gyroStick({ x: -60, y: 0, z: 0 }, 270, 100)[0] < -0.3);
});

test("a still hand does nothing and nothing exceeds a full stick", () => {
  assert.deepEqual(gyroStick({ x: 0.5, y: 0.5, z: 0 }, 90, 100), [0, 0]);
  assert.deepEqual(gyroStick({ x: NaN, y: 0, z: 0 }, 90, 100), [0, 0]);
  near(Math.hypot(...gyroStick({ x: 900, y: 900, z: 0 }, 90, 200)), 1);
  near(Math.hypot(...addSticks([1, 0], [0.6, 0.8])), 1);
});

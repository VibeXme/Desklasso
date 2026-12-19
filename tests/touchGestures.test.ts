import assert from "node:assert/strict";
import test from "node:test";
import { NO_GESTURE, twoFingerStep } from "../src/lib/touchGestures.ts";

/** Both fingers move in turn, as a phone reports them. */
function gesture(first: [number, number], second: [number, number], steps = 5) {
  const at = [{ x: 100, y: 200 }, { x: 200, y: 200 }];
  const apart = () => Math.hypot(at[0].x - at[1].x, at[0].y - at[1].y);
  let state = NO_GESTURE;
  for (let step = 0; step < steps; step++) {
    for (const [finger, [dx, dy]] of [first, second].entries()) {
      const before = apart();
      at[finger].x += dx;
      at[finger].y += dy;
      state = twoFingerStep(state, dx, dy, apart() - before);
    }
  }
  return state.kind;
}

test("two fingers going the same way scroll, and apart or together zoom", () => {
  assert.equal(gesture([0, 3], [0, 3], 1), null);
  assert.equal(gesture([0, 4], [0, 4]), "scroll");
  assert.equal(gesture([4, 0], [4, 0]), "scroll");
  assert.equal(gesture([-4, 0], [4, 0]), "pinch");
  assert.equal(gesture([4, 1], [-4, 1]), "pinch");
});

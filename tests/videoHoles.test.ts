import assert from "node:assert/strict";
import test from "node:test";
import { cornerRadius } from "../src/lib/videoHoles.ts";

test("pixel radii pass through", () => {
  assert.deepEqual(cornerRadius("6px", 200, 42), { rx: 6, ry: 6 });
});

test("a pill's radius is capped at half its height", () => {
  assert.deepEqual(cornerRadius("28px", 400, 46), { rx: 28, ry: 23 });
});

test("a round button becomes an ellipse the size of the button", () => {
  assert.deepEqual(cornerRadius("50%", 60, 60), { rx: 30, ry: 30 });
});

test("elliptical percentages use width and height separately", () => {
  assert.deepEqual(cornerRadius("30% 50%", 100, 40), { rx: 30, ry: 20 });
});

test("square corners need no rounding", () => {
  assert.deepEqual(cornerRadius("0px", 100, 40), { rx: 0, ry: 0 });
  assert.deepEqual(cornerRadius("", 100, 40), { rx: 0, ry: 0 });
});

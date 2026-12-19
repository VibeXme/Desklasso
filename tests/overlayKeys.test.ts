import assert from "node:assert/strict";
import test from "node:test";
import { afterOverlayKey, type OverlayKey, type OverlayState } from "../src/lib/overlayKeys.ts";

const after = (state: OverlayState, ...keys: OverlayKey[]) => keys.reduce((now, key) => afterOverlayKey(key, now), state);
const host: OverlayState = { on: true, hidden: false, stats: true, voices: true, bar: null };
const viewer: OverlayState = { ...host, on: false, bar: true };

test("each overlay key pressed twice changes nothing", () => {
  for (const state of [host, { ...host, on: false }, viewer, { ...viewer, on: true }])
    for (const key of ["open", "stats", "voice"] as const) assert.deepEqual(after(state, key, key), state, key);
  assert.deepEqual(after(host, "all", "all"), host);
  assert.deepEqual(after(viewer, "all", "all"), viewer);
});

test("F6 and F7 touch only their own part", () => {
  assert.deepEqual(after(host, "stats"), { ...host, stats: false });
  assert.deepEqual(after(host, "voice"), { ...host, voices: false });
  assert.deepEqual(after(viewer, "stats"), { ...viewer, stats: false, bar: false });
  assert.equal(after({ ...host, on: false }, "voice").on, false);
});

test("what F8 hid comes back with any key", () => {
  for (const key of ["open", "stats", "voice", "all"] as const) assert.deepEqual(after(host, "all", key), host, key);
  assert.equal(after({ ...host, on: false }, "all").on, true);
});

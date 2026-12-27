import assert from "node:assert/strict";
import test from "node:test";
import { keyboardCodeToAtScancode } from "../src/config/scancodes.ts";
// @ts-expect-error the page a browser guest gets is plain JavaScript
import * as wire from "../src-tauri/src/net/hybrid/web/wire.js";

const bytes = (buffer: ArrayBuffer) => [...new Uint8Array(buffer)].slice(17);

test("a browser guest's keys are the app's keys", () => {
  assert.ok(Object.keys(wire.SCANCODES).length > 90);
  for (const [code, scancode] of Object.entries(wire.SCANCODES)) assert.equal(scancode, keyboardCodeToAtScancode(code), code);
  for (const code of ["KeyA", "Escape", "MetaLeft", "OSRight", "NumpadEnter", "IntlYen", "F12"]) assert.ok(wire.SCANCODES[code], code);
});

test("packets have the host's layout", () => {
  assert.deepEqual(bytes(wire.key(0xe01d, true, 2)), [5, 0, 0, 0xe0, 0x1d, 1, 2]);
  assert.deepEqual(bytes(wire.mouseButton(2, false)), [3, 2, 0]);
  assert.deepEqual(bytes(wire.wheel(0, -120)), [4, 0, 0, 0xff, 0x88]);
  assert.deepEqual(bytes(wire.character(0x1f600)), [8, 0, 1, 0xf6, 0]);
  const first = new DataView(wire.mouseButton(0, true)), next = new DataView(wire.mouseButton(0, true));
  assert.equal(next.getBigUint64(1) - first.getBigUint64(1), 1n);
});

test("moves keep their fractions and carry the whole way so far", () => {
  const read = (buffer: ArrayBuffer) => [18, 22, 26, 30].map((at) => new DataView(buffer).getInt32(at));
  assert.deepEqual(read(wire.moveBy(1.6, -0.4)), [1, 0, 1, 0]);
  assert.deepEqual(read(wire.moveBy(1.6, -0.8)), [2, -1, 3, -1]);
});

test("a controller becomes an Xbox controller", () => {
  const buttons = Array.from({ length: 17 }, () => ({ pressed: false, value: 0 }));
  buttons[0] = { pressed: true, value: 1 };
  buttons[7] = { pressed: true, value: 0.5 };
  const state = wire.readPad({ buttons, axes: [1, 1, 0, -1] });
  assert.deepEqual(state, { buttons: 0x1000, triggers: [0, 128], axes: [32767, -32767, 0, 32767] });
  assert.deepEqual(bytes(wire.gamepad(state)), [6, 0, 0x10, 0, 0, 128, 0x7f, 0xff, 0x80, 1, 0, 0, 0x7f, 0xff]);
});

test("the pointer lands on the picture, not on the black bars", () => {
  const box = { left: 0, top: 0, width: 1000, height: 1000 }, picture = { width: 1920, height: 1080 };
  assert.deepEqual(wire.onPicture(box, picture, 500, 500), [0.5, 0.5]);
  assert.deepEqual(wire.onPicture(box, picture, 0, 0).map(Math.round), [0, 0]);
  assert.equal(wire.onPicture(box, picture, 500, 1000 - (1000 - 562.5) / 2)[1], 1);
});

test("control messages and rumble are read", () => {
  assert.deepEqual(wire.read(wire.control({ type: "ping", client_ts_us: 7 }).buffer), { type: "ping", client_ts_us: 7 });
  assert.deepEqual(wire.read(new Uint8Array([6, 255, 0, 0]).buffer), { type: "rumble", large: 1, small: 0 });
  assert.equal(wire.read(new Uint8Array([8, 1]).buffer), null);
});

test("room messages have the app's layout, and a guest can't pass for the host", () => {
  const sent = wire.social(wire.HOST, { type: "ask_control" });
  assert.deepEqual([...sent.slice(0, 4)], [8, 0, 0xfe, 0]);
  const passedOn = wire.social(wire.EVERYONE, { type: "disconnect", reason: "bye" });
  passedOn[1] = 2;
  assert.deepEqual(wire.read(passedOn.buffer), { type: "social", from: 2, message: { type: "disconnect", reason: "bye" } });
});

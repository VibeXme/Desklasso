import assert from "node:assert/strict";
import test from "node:test";
import { BAR, keepInside } from "../src/lib/miniBox.ts";
import { sizeName, unpackLook } from "../src/lib/streamPreview.ts";
import { findPlaces } from "../src/lib/switcher.ts";

test("the quick switcher finds parts of names, best ones first", () => {
  const places = ["Shared screen", "Mute", "Unmute me", "Riya: Call"].map((label) => ({ id: label, label, kind: label.includes(":") ? "Friend" : "Action", run: () => {} }));
  const found = (text: string) => findPlaces(places, text).map((place) => place.label);
  assert.equal(found("").length, 4);
  assert.deepEqual(found("mute"), ["Mute", "Unmute me"]);
  assert.deepEqual(found("call riya"), ["Riya: Call"]);
  assert.deepEqual(found("friend"), ["Riya: Call"]);
  assert.deepEqual(found("xyz"), []);
});

test("the small player always stays in the window", () => {
  for (const window of [{ width: 1280, height: 800 }, { width: 400, height: 300 }]) {
    for (const box of [{ right: -500, bottom: 9_000, width: 5_000 }, { right: NaN, bottom: NaN, width: NaN }, { right: 16, bottom: 16, width: 360 }]) {
      const { right, bottom, width } = keepInside(box, window);
      assert.ok(right >= 8 && bottom >= 8 && right + width <= window.width - 8 + 0.01, JSON.stringify({ right, width, window }));
      assert.ok(bottom + width * 9 / 16 + BAR <= window.height, JSON.stringify({ bottom, width, window }));
    }
  }
});

test("a look at the stream is unpacked the way Rust packs it", () => {
  const head = new TextEncoder().encode(JSON.stringify({ app: "Édit", width: 2560, height: 1440, picture_width: 1, picture_height: 1 }));
  const bytes = new Uint8Array(4 + head.length + 4);
  new DataView(bytes.buffer).setUint32(0, head.length, true);
  bytes.set(head, 4);
  bytes.set([1, 2, 3, 255], 4 + head.length);
  const { look, pixels } = unpackLook(bytes.buffer);
  assert.equal(look.app, "Édit");
  assert.deepEqual([...pixels], [1, 2, 3, 255]);
  assert.deepEqual([sizeName(2560, 1440), sizeName(3840, 2160), sizeName(1366, 768)], ["1440p", "4K", "1366 × 768"]);
});

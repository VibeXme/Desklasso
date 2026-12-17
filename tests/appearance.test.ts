import assert from "node:assert/strict";
import test from "node:test";
import {
  DEFAULT_APPEARANCE,
  contrastRatio,
  countDeclarations,
  paletteFromPixels,
  parseAppearance,
  readableAccent,
  safeCustomCss,
} from "../src/lib/appearance.ts";

test("contrast runs from 1 for the same colour to 21 for black on white", () => {
  assert.equal(contrastRatio("#123456", "#123456"), 1);
  assert.ok(Math.abs(contrastRatio("#000000", "#ffffff") - 21) < 0.01);
});

test("a saved look with odd values falls back to safe ones", () => {
  assert.deepEqual(parseAppearance(null), { ...DEFAULT_APPEARANCE, preset: null });
  const look = parseAppearance({ blur: 900, opacity: -3, base: "neon", accent: "red", preset: "nope", customCssOn: "yes" });
  assert.equal(look.blur, 40);
  assert.equal(look.opacity, 40);
  assert.equal(look.base, DEFAULT_APPEARANCE.base);
  assert.equal(look.accent, DEFAULT_APPEARANCE.accent);
  assert.equal(look.preset, null);
  assert.equal(look.customCssOn, false);
});

test("custom CSS can't load anything from the network", () => {
  const css = safeCustomCss(`@import "https://x.test/a.css";
.a { background: url(https://x.test/p.png); }
.b { background: image-set("https://x.test/q.png" 1x); }
.c { background: u\\72l(https://x.test/r.png); }
.d { background: url(https://x.test/s.png`);
  assert.doesNotMatch(css, /url\s*\(|image-set|@import\s*"/i);
  assert.match(css, /@import removed/);
});

test("the declaration counter skips comments and selectors", () => {
  assert.equal(countDeclarations("/* a: b; */ .x:hover { color: red; --vmax-radius: 8px } a { }"), 2);
  assert.equal(countDeclarations(""), 0);
});

test("accents taken from a picture stay readable on the surface", () => {
  const dark = "#0b0f14";
  assert.ok(contrastRatio(readableAccent("#102040", dark), dark) >= 4.5);
  const pixels = new Uint8ClampedArray([20, 60, 200, 255, 20, 60, 200, 255, 230, 120, 20, 255, 0, 0, 0, 255]);
  const palette = paletteFromPixels(pixels, dark);
  assert.equal(palette.length, 2);
  for (const colour of palette) assert.ok(contrastRatio(colour, dark) >= 4.5);
});

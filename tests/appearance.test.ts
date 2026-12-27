import assert from "node:assert/strict";
import test from "node:test";
import {
  BACKDROPS,
  BASE_THEMES,
  DEFAULT_APPEARANCE,
  PRESETS,
  backdropStyle,
  contrastRatio,
  countDeclarations,
  lookCode,
  loadAppearance,
  lookFromCode,
  overrideTokens,
  paletteFromPixels,
  parseAppearance,
  readableAccent,
  safeCustomCss,
  surpriseLook,
  withMyLook,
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
  const odd = parseAppearance({ keys: "spiky", overlaySide: "top", contrast: "yes" });
  assert.deepEqual([odd.keys, odd.overlaySide, odd.contrast], ["normal", "left", false]);
});

test("a shared look arrives whole, without CSS, and a bad code is refused", () => {
  const mine = { ...DEFAULT_APPEARANCE, base: "plum" as const, scale: 115, font: "mono" as const, backdrop: "wallpaper" as const, customCss: "a{}", customCssOn: true };
  const code = lookCode(mine);
  const theirs = lookFromCode(` ${code}\n`, { ...DEFAULT_APPEARANCE, customCss: "b{}" });
  assert.deepEqual([theirs?.base, theirs?.scale, theirs?.font, theirs?.backdrop, theirs?.customCss], ["plum", 115, "mono", "aurora", "b{}"]);
  assert.ok(code.startsWith("DESKLASSO-"));
  assert.equal(lookFromCode(code.replace("DESKLASSO-", "VMAX-"), DEFAULT_APPEARANCE)?.base, "plum", "codes from before 8.2 still open");
  for (const bad of ["", "hello", "VMAX-%%%", "VMAX-MQ==", "DESKLASSO-MQ==", code.slice(10)]) assert.equal(lookFromCode(bad, DEFAULT_APPEARANCE), null);
});

test("saving a look under the same name replaces it", () => {
  const looks = withMyLook(withMyLook([], "Desk", DEFAULT_APPEARANCE), "Desk", { ...DEFAULT_APPEARANCE, scale: 90 });
  assert.deepEqual(looks.map((item) => [item.name, item.look.scale]), [["Desk", 90]]);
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

test("every base theme and look preset meets readable contrast", () => {
  for (const theme of BASE_THEMES) {
    assert.ok(contrastRatio(theme.colors.text, theme.colors.base) >= 7, `${theme.id} text on base contrast too low`);
    assert.ok(contrastRatio(theme.colors.muted, theme.colors.card) >= 4.5, `${theme.id} muted on card contrast too low`);
  }
  for (const preset of PRESETS) {
    const look = parseAppearance({ ...preset.values, preset: preset.id });
    assert.equal(look.preset, preset.id);
    assert.equal(look.base, preset.values.base);
    assert.equal(look.backdrop, preset.values.backdrop);
    const theme = BASE_THEMES.find((item) => item.id === look.base);
    assert.ok(theme, `missing base theme ${look.base}`);
    assert.ok(contrastRatio(look.accent, theme.colors.base) >= 4.5, `${preset.id} accent is hard to read`);
  }
  for (const { id } of BACKDROPS) {
    assert.equal(parseAppearance({ backdrop: id }).backdrop, id);
    // Drawn pages are part of the app; nothing may be fetched.
    assert.doesNotMatch(backdropStyle(id, "#15120d").image, /url\((?!"data:image\/svg)|undefined|NaN|INK/);
  }
});

test("a surprise is always a whole, readable look and keeps your own settings", () => {
  for (let i = 0; i < 200; i++) {
    let n = i;
    const look = surpriseLook({ ...DEFAULT_APPEARANCE, scale: 115, customCss: "a{}" }, () => Math.abs(Math.sin(++n * 78.233) * 43758.5453) % 1);
    assert.deepEqual(parseAppearance(look), look);
    assert.notEqual(look.base, DEFAULT_APPEARANCE.base);
    assert.deepEqual([look.scale, look.customCss], [115, "a{}"]);
    const theme = BASE_THEMES.find((item) => item.id === look.base);
    assert.ok(theme && contrastRatio(look.accent, theme.colors.base) >= 4.5, `${look.base} with ${look.accent}`);
  }
  assert.ok(surpriseLook(DEFAULT_APPEARANCE, () => 1).base);
});

test("a saved Manga Ink gets the new page, one with another backdrop keeps it", () => {
  const old = { preset: "manga-ink", base: "ink", accent: "#141414", backdrop: "halftone", scale: 110 };
  const look = parseAppearance(old);
  assert.deepEqual([look.backdrop, look.preset, look.scale], ["manga", "manga-ink", 110]);
  assert.equal(parseAppearance({ ...old, preset: null }).backdrop, "halftone");
});

test("wallpaper options are clamped and validated", () => {
  const custom = parseAppearance({ backdrop: "wallpaper", wallpaperDim: 200, wallpaperBlur: -5, wallpaperFit: "contain" });
  assert.equal(custom.backdrop, "wallpaper");
  assert.equal(custom.wallpaperDim, 75);
  assert.equal(custom.wallpaperBlur, 0);
  assert.equal(custom.wallpaperFit, "contain");
  assert.equal(parseAppearance({ wallpaperFit: "stretch" }).wallpaperFit, DEFAULT_APPEARANCE.wallpaperFit);
});

test("accents taken from a picture stay readable on the surface", () => {
  const dark = "#0b0f14";
  assert.ok(contrastRatio(readableAccent("#102040", dark), dark) >= 4.5);
  const pixels = new Uint8ClampedArray([20, 60, 200, 255, 20, 60, 200, 255, 230, 120, 20, 255, 0, 0, 0, 255]);
  const palette = paletteFromPixels(pixels, dark);
  assert.equal(palette.length, 2);
  for (const colour of palette) assert.ok(contrastRatio(colour, dark) >= 4.5);
});

test("custom CSS colours win over the look, and other rules stay as written", () => {
  assert.equal(overrideTokens(":root { --vmax-accent: #f00; color: red }"), ":root { --vmax-accent: #f00 !important; color: red }");
  assert.equal(overrideTokens(":root{--vmax-radius:8px}"), ":root{--vmax-radius:8px !important}");
  assert.equal(overrideTokens("a{--vmax-line:#000 !important;}"), "a{--vmax-line:#000 !important;}");
});

test("a new installation starts with the original dark look, marked as chosen", () => {
  Object.assign(globalThis, { localStorage: { getItem: () => null } });
  assert.equal(loadAppearance().preset, PRESETS[0].id);
  assert.equal(PRESETS[0].name, "Frosted Obsidian");
});

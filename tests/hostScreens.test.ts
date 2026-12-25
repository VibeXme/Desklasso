import assert from "node:assert/strict";
import test from "node:test";
import { nextScreen, parseHostScreens, screenLabel } from "../src/lib/hostScreens.ts";

const two = [
  { id: "\\\\.\\DISPLAY1", width: 2560, height: 1440, main: true },
  { id: "\\\\.\\DISPLAY2", width: 1920, height: 1080 },
];

test("Ctrl+Shift+D goes Automatic, each screen, then back to Automatic", () => {
  const menu = { displays: two, current: null as string | null, can_switch: true, can_ask: false };
  menu.current = nextScreen(menu);
  assert.equal(menu.current, two[0].id);
  menu.current = nextScreen(menu);
  assert.equal(menu.current, two[1].id);
  assert.equal(nextScreen(menu), null);
});

test("screens are named the way a person reads them", () => {
  assert.equal(screenLabel(two, two[0]), "Main screen · 2560×1440");
  assert.equal(screenLabel(two, two[1]), "Screen 2 · 1920×1080");
});

test("a host message with a missing or unknown screen falls back safely", () => {
  assert.equal(parseHostScreens(null), null);
  assert.equal(parseHostScreens({ displays: "x" }), null);
  const parsed = parseHostScreens({ displays: [two[0], { id: 3 }], current: "gone", can_switch: true });
  assert.deepEqual(parsed, { displays: [two[0]], current: null, can_switch: false, can_ask: false, can_combine: false });
  assert.equal(parseHostScreens({ displays: two, can_ask: true })?.can_ask, true);
});

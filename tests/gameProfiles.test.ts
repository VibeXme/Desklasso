import assert from "node:assert/strict";
import test from "node:test";
import { profileFor, readProfiles } from "../src/lib/gameProfiles.ts";

test("broken saved settings fall back to the usual ones", () => {
  assert.deepEqual(readProfiles("not json"), {});
  assert.deepEqual(readProfiles(null), {});
  const { Hades } = readProfiles(JSON.stringify({ Hades: { mbps: -4, fps: 61, layout: null } }));
  assert.equal(Hades.mbps, null);
  assert.equal(Hades.fps, 0);
  assert.ok(Hades.layout.placements);
  assert.equal(readProfiles(JSON.stringify({ a: null })).a.mbps, null);
});

test("a game is found however its launcher spells it", () => {
  const profiles = readProfiles(JSON.stringify({ "Baldur's Gate 3": { mbps: 20, fps: 60 } }));
  assert.equal(profileFor(profiles, "Baldur’s Gate 3™".replace("™", "")), "Baldur's Gate 3");
  assert.equal(profileFor(profiles, "Baldur's Gate"), null);
});

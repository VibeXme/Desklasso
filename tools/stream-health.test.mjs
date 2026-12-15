// Run: node tools/stream-health.test.mjs
import assert from "node:assert/strict";
import { diagnose, recordProblem } from "../src/lib/streamHealth.ts";

const good = { captureFps: 60, receivedFps: 60, usualFps: 60, drawnFps: 60, lostFrames: 0, lossPct: 0, pingMs: 12, jitterMs: 1, encodeMs: 4, relayed: false };
const is = (patch, level, label) => {
  const result = diagnose({ ...good, ...patch });
  assert.deepEqual([result.level, result.label], [level, label], JSON.stringify(patch));
};
is({}, "good", "Steady");
is({ captureFps: null, receivedFps: null, usualFps: null, drawnFps: null, encodeMs: null }, "good", "Steady");
is({ receivedFps: 56, drawnFps: 55 }, "good", "Steady"); // measuring noise
is({ captureFps: 2, receivedFps: 2, drawnFps: 2 }, "good", "Steady"); // still screen
is({ captureFps: 0, receivedFps: 0, drawnFps: 0 }, "good", "Steady");
is({ captureFps: 144 }, "good", "Steady"); // fast monitor, 60 FPS stream
is({ receivedFps: 0, drawnFps: 0 }, "poor", "No data");
is({ encodeMs: 25, receivedFps: 40, drawnFps: 40 }, "poor", "Host is busy");
is({ encodeMs: 20 }, "good", "Steady"); // idle GPU, still 60 FPS
is({ captureFps: null, usualFps: null, drawnFps: null, receivedFps: 2, encodeMs: 20 }, "good", "Steady"); // host page, still screen
is({ captureFps: null, usualFps: null, drawnFps: null, receivedFps: 38, encodeMs: 26 }, "poor", "Host is busy");
is({ receivedFps: 40, drawnFps: 40, lossPct: 9 }, "poor", "Packet loss");
is({ receivedFps: 40, drawnFps: 40, jitterMs: 20 }, "poor", "Unstable network");
is({ receivedFps: 40, drawnFps: 40 }, "poor", "Late frames");
is({ lostFrames: 1 }, "poor", "Late frames");
is({ drawnFps: 40 }, "poor", "This device is slow");
is({ drawnFps: 40, jitterMs: 15 }, "fair", "Catching up"); // bunched frames skipped to catch up
is({ drawnFps: 40, afterNetworkTrouble: true }, "fair", "Catching up"); // the second after a burst
is({ lossPct: 5 }, "fair", "Packet loss"); // all repaired
is({ pingMs: 120 }, "fair", "High ping");

const bad = diagnose({ ...good, receivedFps: 0 });
const t = (s) => new Date(1_000_000 + s * 1000);
let events = recordProblem([], diagnose(good), t(0));
assert.equal(events.length, 0);
for (const s of [0, 1, 2]) events = recordProblem(events, bad, t(s));
assert.deepEqual([events.length, events[0].seconds], [1, 3]);
events = recordProblem(events, bad, t(60));
assert.equal(events.length, 2);
for (let s = 100; s < 1000; s += 30) events = recordProblem(events, bad, t(s));
assert.equal(events.length, 20);
console.log("stream health ok");

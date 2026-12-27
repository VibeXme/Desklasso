import assert from "node:assert/strict";
import test from "node:test";
import { buildAppReport, buildDiagnosticsReport, buildHostReport, codecFromPipeline, totalDelay } from "../src/lib/diagnostics.ts";

test("the codec line follows the host's encoder when the page never sees frames", () => {
  assert.equal(codecFromPipeline("Hardware H.264 1920x1080 4:2:0 Full Range (Opus Audio)"), "H.264");
  assert.equal(codecFromPipeline("Hardware H.265 1920x1080 4:2:0 Full Range (Opus Audio)"), "H.265");
  assert.equal(codecFromPipeline("Software AV1 1280x720"), "AV1");
  assert.equal(codecFromPipeline("Waiting for Windows display"), null);
  assert.equal(codecFromPipeline(null), null);
});

test("the whole delay counts what is known, and stays unknown without the parts every stream has", () => {
  assert.equal(totalDelay([4, 10, 3], [2, null, 1]), 20);
  assert.equal(totalDelay([4, 10, 3], [null, null, null]), 17);
  assert.equal(totalDelay([4, null, 3], [2, 5, 1]), null);
  assert.match(buildDiagnosticsReport({ captureMs: 1.5, totalMs: 20, keyframesPerMinute: 3 }), /capture +1\.50 ms[^]*total +20\.00 ms[^]*keyframes +3 asked/);
});

test("the report names the network and where frames went, and shows unknown as a dash", () => {
  const report = buildDiagnosticsReport({ natType: "symmetric", jitterMs: 3.25, drops: { "lost": 4, "decoder": null } }, { now: new Date(0) });
  assert.match(report, /nat +symmetric/);
  assert.doesNotMatch(report, / why /);
  assert.match(buildDiagnosticsReport({ nativePath: false, nativeProblem: "No decoder" }), /decoder +WebCodecs\n +why +No decoder/);
  assert.match(report, /jitter +3\.25 ms/);
  assert.match(report, /\[drops\]\n +lost +4\n +decoder +—/);
  const host = buildHostReport({ pipeline: "Hardware H.265", encodeMs: 4, fps: 60, targetMbps: 20, path: "Direct", rttMs: null, lossPct: 0, guestsMs: [12.4], events: [] });
  assert.match(host, /guests +12 ms/);
  assert.match(host, /rtt +—/);
});

test("a report about the app itself names the network and the problem", () => {
  assert.equal(buildAppReport("cone", "It broke", new Date(0)), "Desklasso diagnostics\n  time       1970-01-01T00:00:00.000Z\n  nat        cone\n  problem    It broke\n");
  assert.doesNotMatch(buildAppReport(null), /problem/);
});

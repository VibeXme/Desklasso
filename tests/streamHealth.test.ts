import assert from "node:assert/strict";
import test from "node:test";
import { addSecond, diagnose, NEW_SESSION, recordProblem, sessionReport, type StreamSample } from "../src/lib/streamHealth.ts";

const good: StreamSample = { captureFps: 60, receivedFps: 58, usualFps: 58, drawnFps: 58, lostFrames: 0, lossPct: 0, pingMs: 18, jitterMs: 1, encodeMs: 7, relayed: false };

test("a swinging ping is not a problem while every frame arrives on time", () => {
  const health = diagnose({ ...good, jitterMs: 35 });
  assert.deepEqual([health.level, health.label], ["fair", "Uneven ping"]);
  assert.equal(recordProblem([], health, new Date()).length, 0, "nothing goes under Recent problems");
});

test("a software-encoding host gets the blame for its own late replies", () => {
  const busy = diagnose({ ...good, jitterMs: 35, encodeMs: 10 });
  assert.match(busy.fix, /host PC is busy/);
  const idle = diagnose({ ...good, jitterMs: 35, encodeMs: 2 });
  assert.doesNotMatch(idle.fix, /host PC is busy/);
});

test("a swinging ping that costs frames is still an unstable network", () => {
  const health = diagnose({ ...good, receivedFps: 40, drawnFps: 40, jitterMs: 35 });
  assert.deepEqual([health.level, health.label], ["poor", "Unstable network"]);
});

test("an encoder that takes 119 ms a frame is the host's problem, not the network's", () => {
  const health = diagnose({ ...good, captureFps: 6, receivedFps: 6, usualFps: 7, drawnFps: 6, encodeMs: 118.75, jitterMs: 35 });
  assert.deepEqual([health.level, health.label], ["poor", "Host is busy"]);
});

test("the session summary counts stretches of trouble, not seconds", () => {
  const bad = diagnose({ ...good, receivedFps: 40, drawnFps: 40, jitterMs: 35 });
  const seconds = [good, good, bad, bad, good, bad].map((item) => ("level" in item ? item : diagnose(item)));
  const total = seconds.reduce((sum, health, index) => addSecond(sum, health, { pingMs: 20 + index * 2, jitterMs: index, lossPct: index }), NEW_SESSION);
  assert.deepEqual([total.seconds, total.stretches, total.longest, total.causes["Unstable network"], total.pingMax], [6, 2, 2, 3, 30]);
  assert.match(sessionReport(total), /50\.0 % without trouble[\s\S]*20\.0 times a minute, longest 2 s[\s\S]*25 ms average[\s\S]*5 ms at worst[\s\S]*4 s with 2 % or more, 5\.0 % at worst/);
  assert.match(sessionReport(NEW_SESSION), /nothing measured/);
});

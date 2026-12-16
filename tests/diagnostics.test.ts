import assert from "node:assert/strict";
import test from "node:test";
import { codecFromPipeline } from "../src/lib/diagnostics.ts";

test("the codec line follows the host's encoder when the page never sees frames", () => {
  assert.equal(codecFromPipeline("Hardware H.264 1920x1080 4:2:0 Full Range (Opus Audio)"), "H.264");
  assert.equal(codecFromPipeline("Hardware H.265 1920x1080 4:2:0 Full Range (Opus Audio)"), "H.265");
  assert.equal(codecFromPipeline("Software AV1 1280x720"), "AV1");
  assert.equal(codecFromPipeline("Waiting for Windows display"), null);
  assert.equal(codecFromPipeline(null), null);
});

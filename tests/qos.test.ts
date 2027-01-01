import assert from "node:assert/strict";
import test from "node:test";
import { qosLabel, type QosStatus } from "../src/lib/qos.ts";

test("the QoS pill says what happens to packets, and nothing while it is off", () => {
  const status: QosStatus = { enabled: true, state: "active", backend: "qWave", dscp_class: "EF", reason: null, warning: false };
  assert.equal(qosLabel(status), "ACTIVE · DSCP EF (qWave)");
  assert.equal(qosLabel({ ...status, state: "unavailable", reason: "qWave service stopped" }), "UNAVAILABLE · qWave service stopped");
  assert.match(qosLabel({ ...status, state: "fallback" }) ?? "", /^FALLBACK/);
  assert.equal(qosLabel({ ...status, enabled: false, state: "off" }), null);
  assert.equal(qosLabel(null), null);
});

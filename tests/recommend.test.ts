import { test } from "node:test";
import assert from "node:assert/strict";
import { recommendPreset } from "../src/config/recommend.ts";

const rtx = { name: "NVIDIA GeForce RTX 3060 Laptop GPU", vendor_id: 0x10de };
const base = { gpus: [rtx], cores: 12, refreshHz: 144, screenWidth: 1920, uploadMbps: 50 };

test("no hardware encoder stays at 1080p60", () => {
  assert.equal(recommendPreset({ ...base, gpus: [] }).id, "gaming_1080p60");
});
test("few cores stay at 1080p60", () => {
  assert.equal(recommendPreset({ ...base, cores: 4 }).id, "gaming_1080p60");
});
test("strong GPU, fast screen and upload picks 120 FPS", () => {
  assert.equal(recommendPreset(base).id, "competitive_1080p120");
});
test("60 Hz screen stays at 60 FPS", () => {
  assert.equal(recommendPreset({ ...base, refreshHz: 60 }).id, "gaming_1080p60");
});
test("slow upload stays at 60 FPS", () => {
  assert.equal(recommendPreset({ ...base, uploadMbps: 30 }).id, "gaming_1080p60");
});
test("1440p screen and fast upload picks 1440p 120", () => {
  assert.equal(recommendPreset({ ...base, screenWidth: 2560, uploadMbps: 100 }).id, "lan_1440p120");
});
test("integrated Intel graphics stays at 60 FPS", () => {
  assert.equal(recommendPreset({ ...base, gpus: [{ name: "Intel(R) UHD Graphics", vendor_id: 0x8086 }] }).id, "gaming_1080p60");
});

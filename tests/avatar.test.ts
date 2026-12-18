import assert from "node:assert/strict";
import test from "node:test";
import { MAX_AVATAR_BYTES, safeAvatarUrl } from "../src/lib/avatar.ts";

test("safeAvatarUrl allows compact raster data URLs and blocks unsafe inputs", () => {
  const sample = "data:image/jpeg;base64,/9j/4AAQSkZJRgABAQAAAQ==";
  assert.equal(safeAvatarUrl(sample), sample);
  assert.equal(safeAvatarUrl("data:image/png;base64,iVBORw0KGgo="), "data:image/png;base64,iVBORw0KGgo=");
  assert.equal(safeAvatarUrl("data:image/webp;base64,UklGRh4AAABXRUJQ"), "data:image/webp;base64,UklGRh4AAABXRUJQ");
  assert.equal(safeAvatarUrl("https://evil.example/avatar.png"), null);
  assert.equal(safeAvatarUrl("data:image/svg+xml;base64,PHN2Zz4="), null);
  assert.equal(safeAvatarUrl("javascript:alert(1)"), null);
  assert.equal(safeAvatarUrl(""), null);
  assert.equal(safeAvatarUrl(null), null);
  const tooLong = `data:image/jpeg;base64,${"A".repeat(60_000)}`;
  assert.ok(tooLong.length > MAX_AVATAR_BYTES);
  assert.equal(safeAvatarUrl(tooLong), null);
});

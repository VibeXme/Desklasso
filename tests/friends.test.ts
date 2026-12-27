import assert from "node:assert/strict";
import test from "node:test";
import { cleanName, friendLimits, fromFields, newFriendCode, normalizeFriendCode, pairId, parseAnnouncement, parseBadge, parseBlocked, parseProfile, parseRole, sameGuestName, toFields } from "../src/lib/friends.ts";

test("friend IDs accept a name#ID, any case and spacing, and refuse look-alike characters", () => {
  assert.equal(normalizeFriendCode("Riya#k7q2mx"), "K7Q2MX");
  assert.equal(normalizeFriendCode(" k7q-2mx "), "K7Q2MX");
  assert.equal(normalizeFriendCode("K7Q2M0"), null);
  assert.equal(normalizeFriendCode("K7Q2"), null);
});

test("new friend IDs always pass the check", () => {
  for (let i = 0; i < 200; i++) {
    const code = newFriendCode();
    assert.equal(normalizeFriendCode(code), code);
  }
});

test("both friends get the same pair id", () => {
  assert.equal(pairId("b", "a"), pairId("a", "b"));
  assert.equal(pairId("a", "b"), "a_b");
});

test("Firestore fields round trip", () => {
  const value = { name: "Riya", n: 3, ratio: 0.5, on: true, none: null, list: ["a", 1], map: { inner: false } };
  assert.deepEqual(fromFields(toFields(value) as Record<string, unknown>), value);
});

test("names are cleaned and guests match friends regardless of spacing and case", () => {
  assert.equal(cleanName("  Riya #1\n "), "Riya 1");
  assert.ok(sameGuestName(" riya  k ", "Riya K"));
  assert.ok(!sameGuestName(null, "Riya"));
  assert.ok(!sameGuestName("Riyaa", "Riya"));
});

test("a profile tells a removed picture from one that was never saved", () => {
  const base = { name: "Riya", code: "K7Q2MX" };
  const picture = "data:image/png;base64,AA";
  assert.equal(parseProfile("u", { ...base, avatar: picture })?.avatar, picture);
  assert.equal(parseProfile("u", { ...base, avatar: "" })?.avatar, null);
  assert.equal(parseProfile("u", base)?.avatar, undefined);
  assert.equal(parseProfile("u", { name: "Riya" }), null);
});

test("badges and global announcements parse safely", () => {
  assert.equal(parseBadge(null), null);
  assert.equal(parseBadge({ vip: false, label: "VIP" }), null);
  assert.deepEqual(parseBadge({ vip: true, label: "  Founder  ", tier: "gold" }), {
    vip: true,
    label: "Founder",
    tier: "gold",
  });
  assert.equal(parseAnnouncement(null), null);
  assert.equal(parseAnnouncement({ title: "  ", body: "" }), null);
  assert.deepEqual(parseAnnouncement({ title: "Maintenance", body: "Relay update tonight", kind: "warn", updated: 1234 }), {
    title: "Maintenance",
    body: "Relay update tonight",
    kind: "warn",
    updated: 1234,
  });
});

test("only an explicit owner role is the owner, and a block without a reason still blocks", () => {
  assert.equal(parseRole(null), null);
  assert.equal(parseRole({ role: "owner" }), "owner");
  assert.equal(parseRole({}), "admin");
  assert.equal(parseBlocked(null), null);
  assert.equal(parseBlocked({ reason: " spam " }), "spam");
  assert.equal(parseBlocked({}), "");
});

test("a friend's link never allows more than this PC allows its guests", () => {
  const all = { keyboard: true, mouse: true, controller: true, autoJoin: true };
  assert.deepEqual(friendLimits(all, false, false), { keyboard: true, mouse: true, controller: true });
  assert.deepEqual(friendLimits(all, false, true), { keyboard: false, mouse: false, controller: true });
  assert.deepEqual(friendLimits(all, true, false), { keyboard: false, mouse: false, controller: false });
  assert.deepEqual(friendLimits({ ...all, mouse: false }, false, false), { keyboard: true, mouse: false, controller: true });
});

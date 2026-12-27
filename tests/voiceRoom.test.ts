import assert from "node:assert/strict";
import test from "node:test";
import { readCome } from "../src/lib/friends.ts";
import { readInvite, webInvite } from "../src/lib/inviteLink.ts";
import { EMPTY_SOCIAL, applySocial, onlyWatches } from "../src/lib/social.ts";
import { callTime, isRoomLink, linkQuality, mySound, personHue, readVoiceOptions, roomNews, roomSound, sameRoom, type RoomPerson } from "../src/lib/voiceRoom.ts";

const person = (id: number, name: string | null, more: Partial<RoomPerson> = {}): RoomPerson =>
  ({ id, name, connected: name !== null, avatar: null, muted: false, deafened: false, streaming: false, chat: true, ...more });

test("a voice chat link survives being shared, and is no stream invite", () => {
  const link = "vmax://join/voice?ticket=endpointabc&key=k1";
  assert.equal(readInvite(`come here ${webInvite(link)}.`), link);
  assert.ok(isRoomLink(link));
  assert.ok(!isRoomLink("vmax://join/auto?ticket=endpointabc&key=k1"));
  assert.ok(sameRoom(link, "vmax://join/voice?ticket=other&key=k1"));
  assert.ok(!sameRoom(link, "vmax://join/voice?ticket=endpointabc&key=k2"));
  assert.ok(!sameRoom(null, undefined));
});

test("coming, leaving and sharing are told once, a broken connection is not", () => {
  const ann = person(0, "Ann");
  assert.deepEqual(roomNews([], [person(0, null)]), []);
  assert.deepEqual(roomNews([person(0, null)], [ann]), ["Ann joined the voice chat"]);
  assert.deepEqual(roomNews([ann], [{ ...ann, connected: false }]), []);
  assert.deepEqual(roomNews([{ ...ann, connected: false }], [ann]), []);
  assert.deepEqual(roomNews([ann], [{ ...ann, streaming: true }]), ["Ann shares their screen"]);
  assert.deepEqual(roomNews([ann], []), ["Ann left the voice chat"]);
});

test("a call shows its length, each person's colour and how good the connection is", () => {
  assert.deepEqual([callTime(-5), callTime(61_500), callTime(3_661_000)], ["0:00", "1:01", "1:01:01"]);
  assert.equal(personHue("Riya"), personHue("Riya"));
  assert.ok(["", "Riya", "Sam", "अनु"].every((name) => personHue(name) >= 0 && personHue(name) < 360));
  assert.deepEqual([linkQuality(20, 0), linkQuality(180, 0), linkQuality(20, 9)], [3, 2, 1]);
});

test("every change in a call has its own sound, and deafened means quiet", () => {
  const person = (id: number, more = {}) => ({ id, connected: true, name: `P${id}`, avatar: null, muted: false, deafened: false, streaming: false, chat: true, ...more });
  const room = (...people: ReturnType<typeof person>[]) => ({ link: "x", me: { muted: false, deafened: false }, people });
  assert.equal(roomSound(null, null, false), null);
  assert.equal(roomSound(null, room(), true), "join");
  assert.equal(roomSound(room(person(1)), null, true), "leave");
  assert.equal(roomSound(room(), room(person(1, { name: null })), false), null);
  assert.equal(roomSound(room(), room(person(1)), false), "join");
  assert.equal(roomSound(room(person(1)), room(), false), "leave");
  assert.equal(roomSound(room(person(1)), room(), true), null);
  assert.equal(roomSound(room(person(1)), room(person(1, { streaming: true })), false), "live");
  assert.equal(roomSound(room(person(1, { streaming: true })), room(person(1)), false), "live-off");
  assert.equal(roomSound(room(person(1)), room(person(1, { muted: true })), false), null);
  const me = { muted: false, deafened: false };
  assert.deepEqual([mySound(me, me), mySound(me, { ...me, muted: true }), mySound({ ...me, muted: true }, me), mySound(me, { ...me, deafened: true }), mySound({ ...me, deafened: true }, me)],
    [null, "mute", "unmute", "deafen", "undeafen"]);
});

test("saved voice options are put back in range", () => {
  assert.deepEqual(readVoiceOptions(null), { echo: true, noise: true, gain: true, threshold: null, kbps: 96, duckOn: true, duck: 70, tones: true, previews: true });
  const odd = readVoiceOptions({ echo: false, threshold: 5, kbps: 9999, duck: 100, duckOn: false });
  assert.deepEqual([odd.echo, odd.threshold, odd.kbps, odd.duck, odd.duckOn], [false, null, 96, 70, false]);
});

test("the host's word on control, and guests waiting for it", () => {
  assert.equal(EMPTY_SOCIAL.control, null);
  assert.ok(!onlyWatches(null), "an older host says nothing and lets its guests play");
  const none = applySocial(EMPTY_SOCIAL, { from: 0xfe, message: { type: "control", keyboard: false, mouse: false, controller: false } }, "a");
  assert.ok(onlyWatches(none.control));
  const pad = applySocial(none, { from: 0xfe, message: { type: "control", keyboard: false, mouse: false, controller: true } }, "b");
  assert.ok(!onlyWatches(pad.control));

  const roster = (...ids: number[]) => ({ from: 0xfe, message: { type: "roster" as const, you: 0xfe, people: ids.map((id) => ({ id, name: null, social: true, voice: false, muted: false })) } });
  let host = applySocial(EMPTY_SOCIAL, roster(0xfe, 0, 1), "c");
  for (const from of [1, 0, 1]) host = applySocial(host, { from, message: { type: "ask_control" } }, "d");
  assert.deepEqual(host.wants, [1, 0]);
  assert.deepEqual(applySocial(host, roster(0xfe, 0), "e").wants, [0], "whoever left no longer waits");
});

test("a friend's link leads to a voice chat or a PC, and nothing else is opened", () => {
  assert.equal(readCome("vmax://join/voice?ticket=a&key=b")?.kind, "voice");
  assert.equal(readCome("vmax://join/auto?ticket=a&key=b")?.kind, "invite");
  for (const bad of ["https://example.com", "vmax://wake/x", "vmax://join/", "vmax://join/a b", `vmax://join/${"x".repeat(2_000)}`, null, 5]) assert.equal(readCome(bad), null);
});

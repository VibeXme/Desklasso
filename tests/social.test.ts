import assert from "node:assert/strict";
import test from "node:test";
import { EMPTY_SOCIAL, HOST_ID, addItem, applySocial, personName, setTransfer, transferLabel, type Person } from "../src/lib/social.ts";

const person = (id: number, name: string | null = null): Person => ({ id, name, social: true, voice: false, muted: false });
const roster = (...people: Person[]) => ({ from: HOST_ID, message: { type: "roster" as const, you: 0, people } });

test("people are named, and a message keeps the name of whoever wrote it", () => {
  let state = applySocial(EMPTY_SOCIAL, roster(person(HOST_ID, "Desk"), person(0), person(1)), "0");
  assert.equal(state.me, 0);
  assert.equal(personName(state.people, HOST_ID), "Desk");
  assert.equal(personName(state.people, 1), "Player 2");
  state = applySocial(state, { from: HOST_ID, message: { type: "chat", text: "hi" } }, "1");
  state = applySocial(state, roster(person(0)), "2");
  assert.equal(state.items[0].name, "Desk");
});

test("a file someone offers ends when it is whole, stopped, or they leave", () => {
  const base = applySocial(EMPTY_SOCIAL, roster(person(0), person(1), person(2)), "0");
  const offered = applySocial(base, { from: 1, message: { type: "file_offer", id: 7, name: "a.zip", size: 100 } }, "1");
  const got = (state: typeof base) => { const item = state.items[0]; return item.kind === "file" ? item.got : undefined; };
  assert.equal(got(offered), null);
  // Somebody else's file with the same number is another file.
  assert.equal(got(setTransfer(offered, 2, 7, "stopped")), null);
  const half = applySocial(offered, { from: 1, id: 7, received: 50, path: null }, "2");
  assert.equal(got(half), 50);
  assert.equal(got(applySocial(half, roster(person(0)), "3")), "stopped");
  const done = applySocial(half, { from: 1, id: 7, received: 100, path: "C:/a.zip" }, "3");
  assert.equal(got(applySocial(done, roster(person(0)), "4")), "done");
  assert.equal(transferLabel(100, 100), "99%");
});

test("my file tracks each person apart", () => {
  let state = applySocial(EMPTY_SOCIAL, roster(person(0), person(1), person(2)), "0");
  state = addItem(state, { key: "1", from: 0, name: "You", mine: true, kind: "file", id: 9, file: "b.png", size: 10, sent: {}, got: null });
  state = setTransfer(setTransfer(state, 1, 9, 4), 2, 9, 0);
  state = applySocial(state, { from: 2, message: { type: "file_cancel", id: 9 } }, "2");
  const item = state.items[0];
  assert.deepEqual(item.kind === "file" && item.sent, { 1: 4, 2: "stopped" });
});

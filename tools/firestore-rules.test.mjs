// Checks firebase/firestore.rules in Google's local emulator, never the live database:
//   cd firebase && npx firebase-tools@13 emulators:exec --only firestore --project demo-vmax "node ../tools/firestore-rules.test.mjs"
import assert from "node:assert/strict";

const base = `http://${process.env.FIRESTORE_EMULATOR_HOST}/v1/projects/demo-vmax/databases/(default)/documents`;
const b64 = (value) => Buffer.from(JSON.stringify(value)).toString("base64url");
// The emulator takes unsigned tokens; "owner" skips the rules, like the Firebase Console.
const token = (uid) => uid === "CONSOLE" ? "owner"
  : `${b64({ alg: "none" })}.${b64({ sub: uid, user_id: uid, aud: "demo-vmax", iss: "https://securetoken.google.com/demo-vmax", iat: 0, exp: 9999999999 })}.`;
const value = (v) => typeof v === "number" ? { integerValue: String(v) } : Array.isArray(v) ? { arrayValue: { values: v.map(value) } } : { stringValue: v };

async function send(uid, method, path, body) {
  const reply = await fetch(`${base}${path}`, {
    method,
    headers: { authorization: `Bearer ${token(uid)}`, "content-type": "application/json" },
    body: body && JSON.stringify(body),
  });
  assert.ok([200, 403, 404].includes(reply.status), `${method} ${path}: ${reply.status} ${await reply.clone().text()}`);
  return reply;
}
const fields = (data) => ({ fields: Object.fromEntries(Object.entries(data).map(([key, v]) => [key, value(v)])) });
const mask = (data) => Object.keys(data).map((key) => `updateMask.fieldPaths=${key}`).join("&");
const set = async (uid, path, data) => (await send(uid, "PATCH", `/${path}?${mask(data)}`, fields(data))).status === 200;
const read = async (uid, path) => (await send(uid, "GET", `/${path}`)).status !== 403;
const remove = async (uid, path) => (await send(uid, "DELETE", `/${path}`)).status === 200;
const count = async (uid, collectionId) => (await send(uid, "POST", ":runAggregationQuery", { structuredAggregationQuery: {
  structuredQuery: { from: [{ collectionId }] }, aggregations: [{ alias: "total", count: {} }] } })).status === 200;

const yes = async (what, done) => assert.equal(await done, true, `should be allowed: ${what}`);
const no = async (what, done) => assert.equal(await done, false, `should be refused: ${what}`);

await yes("console", set("CONSOLE", "admins/boss", { role: "owner" }));
for (const [uid, code] of [["boss", "AAAAAA"], ["mod", "BBBBBB"], ["ann", "CCCCCC"], ["bob", "DDDDDD"]]) {
  await yes("own profile", set(uid, `profiles/${uid}`, { name: uid, code, updated: 1 }));
}
const friendship = { members: ["ann", "bob"], from: "ann", to: "bob", status: "pending", created: 1 };
await yes("friend request", set("ann", "friendships/ann_bob", friendship));
await yes("accept", set("bob", "friendships/ann_bob", { status: "accepted", updated: 2 }));
const share = { host: "ann", friend: "bob", updated: 1 };
await yes("share", set("ann", "shares/ann_bob", share));
await yes("friend reads the share", read("bob", "shares/ann_bob"));

// Who can make admins.
const admin = { role: "admin", added: 1 };
await no("a user makes themself admin", set("ann", "admins/ann", admin));
await no("a user makes themself owner", set("ann", "admins/ann", { role: "owner" }));
await no("the owner makes a second owner", set("boss", "admins/mod", { role: "owner", added: 1 }));
await yes("the owner adds an admin", set("boss", "admins/mod", admin));
await no("an admin promotes themself", set("mod", "admins/mod", { role: "owner", added: 1 }));
await no("an admin adds an admin", set("mod", "admins/ann", admin));
await no("an admin removes the owner", remove("mod", "admins/boss"));
await no("the owner removes themself", remove("boss", "admins/boss"));

// Moderation.
const block = (by) => ({ reason: "spam", by, updated: 1 });
await no("a user blocks someone", set("ann", "blocked/bob", block("ann")));
await no("an admin blocks the owner", set("mod", "blocked/boss", block("mod")));
await no("a block in someone else's name", set("mod", "blocked/bob", block("boss")));
await yes("an admin blocks a user", set("mod", "blocked/bob", block("mod")));
await yes("they can see why", read("bob", "blocked/bob"));
await no("others can't", read("ann", "blocked/bob"));
await no("they can't unblock themself", remove("bob", "blocked/bob"));
await yes("an admin renames a user", set("mod", "profiles/bob", { name: "Player", updated: 3 }));
await no("a user renames someone", set("ann", "profiles/bob", { name: "x", updated: 3 }));

// What a block stops, and what it leaves alone.
await no("blocked: rename", set("bob", "profiles/bob", { name: "back", updated: 4 }));
await no("blocked: read a friend's computers", read("bob", "shares/ann_bob"));
await no("blocked: share", set("bob", "shares/bob_ann", { host: "bob", friend: "ann", updated: 1 }));
const knock = { host: "ann", friend: "bob", name: "bob" };
await no("blocked: knock", set("bob", "knocks/ann_bob", knock));
await no("blocked: friend request", set("bob", "friendships/bob_mod", { ...friendship, members: ["bob", "mod"], from: "bob", to: "mod" }));
await yes("blocked: own settings still sync", set("bob", "users/bob", { settings: "{}" }));
await yes("a host still reads their own share", read("ann", "shares/ann_bob"));
await yes("unblock", remove("mod", "blocked/bob"));
await yes("works again", set("bob", "knocks/ann_bob", knock));
await yes("reads again", read("bob", "shares/ann_bob"));

for (const collection of ["profiles", "badges", "blocked", "admins"]) {
  await yes(`an admin counts ${collection}`, count("mod", collection));
}
for (const collection of ["profiles", "blocked", "admins"]) await no(`a user counts ${collection}`, count("ann", collection));

await yes("the owner removes an admin", remove("boss", "admins/mod"));
await no("a removed admin blocks", set("mod", "blocked/ann", block("mod")));
console.log("Firestore rules OK");

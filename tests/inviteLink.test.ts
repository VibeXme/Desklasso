import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { explainNat } from "../src/lib/connectionCheck.ts";
import { readInvite, webInvite } from "../src/lib/inviteLink.ts";

const auto = "vmax://join/auto?ticket=endpointabc123&key=a1b2_-";
const lan = "vmax://join/AB12-CD34?sig=ws%3A%2F%2F192.168.1.4%3A8787&fp=aa%3Abb&transport=quic";

test("a web invite turns back into the same invite", () => {
  for (const invite of [auto, lan]) {
    assert.match(webInvite(invite), /^https:\/\//);
    assert.equal(readInvite(webInvite(invite)), invite);
    assert.equal(new URL(webInvite(invite)).search, "", "the website must not receive the key");
  }
});

test("the tray menu copies the same kind of link", () => {
  const rust = readFileSync(new URL("../src-tauri/src/lib.rs", import.meta.url), "utf8");
  assert.ok(rust.includes(`"${webInvite("vmax://join/")}"`));
});

test("an invite is found inside a message, and codes stay as they are", () => {
  assert.equal(readInvite(`join me: ${webInvite(auto)} ok?`), auto);
  assert.equal(readInvite(`  ${lan}\n`), lan);
  assert.equal(readInvite(auto.replace("vmax", "desklasso")), auto);
  assert.equal(readInvite(`Use ${webInvite(auto)}.`), auto);
  assert.equal(readInvite(" AB12-CD34 "), "AB12-CD34");
  assert.equal(readInvite("https://example.com/join.html#auto?ticket=x"), "https://example.com/join.html#auto?ticket=x");
});

test("every answer of nat_type has its own explanation", () => {
  const rust = readFileSync(new URL("../src-tauri/src/commands.rs", import.meta.url), "utf8");
  const body = rust.slice(rust.indexOf("pub async fn nat_type()"), rust.indexOf("/// Saves a diagnostics report"));
  const answers = [...body.matchAll(/"((?:open|address|symmetric|UDP)[^"]+)"/g)].map((match) => match[1]);
  assert.equal(answers.length, 5);
  assert.equal(new Set(answers.map(explainNat)).size, 5);
  assert.ok(!answers.map(explainNat).includes(explainNat("unknown")));
});

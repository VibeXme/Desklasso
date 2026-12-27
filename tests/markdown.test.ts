import assert from "node:assert/strict";
import test from "node:test";
import { blocks, highlight, inline, mentions } from "../src/lib/markdown.ts";

test("the usual marks work, and code keeps them as they are", () => {
  assert.deepEqual(inline("a **b** *c* `**d**` ~~e~~"), [
    { kind: "text", text: "a " }, { kind: "bold", parts: [{ kind: "text", text: "b" }] }, { kind: "text", text: " " },
    { kind: "italic", parts: [{ kind: "text", text: "c" }] }, { kind: "text", text: " " }, { kind: "code", text: "**d**" },
    { kind: "text", text: " " }, { kind: "strike", parts: [{ kind: "text", text: "e" }] },
  ]);
  assert.deepEqual(inline("snake_case_name 2 * 3 * 4"), [{ kind: "text", text: "snake_case_name 2 * 3 * 4" }]);
  assert.deepEqual(inline("**open"), [{ kind: "text", text: "**open" }]);
});

test("only web addresses become links, without the full stop after them", () => {
  assert.deepEqual(inline("see https://a.example/x_y?z=1. ok"), [
    { kind: "text", text: "see " }, { kind: "link", text: "https://a.example/x_y?z=1" }, { kind: "text", text: ". ok" },
  ]);
  assert.deepEqual(inline("javascript:alert(1) file:///c:/x"), [{ kind: "text", text: "javascript:alert(1) file:///c:/x" }]);
});

test("code blocks and quotes stand on their own", () => {
  assert.deepEqual(blocks("look:\n```ts\nconst a = 1;\n```\n> said\nyes"), [
    { kind: "text", parts: [{ kind: "text", text: "look:" }] },
    { kind: "code", language: "ts", text: "const a = 1;" },
    { kind: "quote", parts: [{ kind: "text", text: "said" }] },
    { kind: "text", parts: [{ kind: "text", text: "yes" }] },
  ]);
});

test("highlighting never loses a character", () => {
  for (const [code, language] of [["const a = \"b\\\"c\"; // d\nf(1.5)", "ts"], ["# x\ndef f(): return 'open", "py"], ["/* never closed", ""]]) {
    assert.equal(highlight(code, language).map((token) => token.text).join(""), code);
  }
  assert.deepEqual(highlight("return 1", "ts").map((token) => token.kind), ["word", "plain", "number"]);
});

test("a mention is the whole name, and none inside code", () => {
  assert.ok(mentions("hey @Ann Lee, look", "ann lee"));
  assert.ok(mentions("**@everyone**", null));
  assert.ok(!mentions("hey @Anna", "Ann"));
  assert.ok(!mentions("mail me@ann", "ann"));
  assert.ok(!mentions("`@Ann`", "Ann"));
});

test("long and odd text is read quickly", () => {
  const start = performance.now();
  for (const text of ["*".repeat(1_800), "**a".repeat(600), "`".repeat(1_800), "_a ".repeat(600)]) blocks(text, "Ann");
  assert.ok(performance.now() - start < 1_000);
});

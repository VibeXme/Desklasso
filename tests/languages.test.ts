import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import test from "node:test";
import { pickLanguage, TEXTS, translate } from "../src/lib/languages.ts";

test("every text has a place for all five languages and at least one translation, and the app still shows it", () => {
  const source = readdirSync("src", { recursive: true, encoding: "utf8" })
    .filter((file) => /\.tsx?$/.test(file) && !file.endsWith("languages.ts"))
    .map((file) => readFileSync(`src/${file}`, "utf8")).join("\n");
  for (const [english, row] of Object.entries(TEXTS)) {
    assert.equal(row.length, 5, english);
    assert.ok(row.some(Boolean), `no translation: ${english}`);
    assert.ok(row.every((text) => text === "" || text.trim()), `only spaces: ${english}`);
    assert.ok(source.includes(english), `no longer in the app: ${english}`);
  }
});

test("a translation keeps the spaces, and unknown texts stay English", () => {
  assert.equal(translate(" Guests ", "de"), " Gäste ");
  assert.equal(translate("Guests", "en"), "Guests");
  assert.equal(translate("toString", "fr"), "toString");
});

test("a text without a translation in one language stays English there", () => {
  TEXTS["Only in Spanish"] = ["Solo en español", "", "", "", ""];
  try {
    assert.equal(translate(" Only in Spanish ", "es"), " Solo en español ");
    assert.equal(translate(" Only in Spanish ", "de"), " Only in Spanish ");
  } finally {
    delete TEXTS["Only in Spanish"];
  }
});

test("the system's first language counts, unless one was picked", () => {
  assert.equal(pickLanguage("", ["pt-BR", "en"]), "pt");
  assert.equal(pickLanguage("", ["ja", "de"]), "en");
  assert.equal(pickLanguage("", []), "en");
  assert.equal(pickLanguage("hi", ["en-IN"]), "hi");
});

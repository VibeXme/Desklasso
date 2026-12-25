import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
// @ts-expect-error a plain script without types
import { fill, srcinfo } from "../packaging/generate.mjs";

test("the AUR file lists what the PKGBUILD says", () => {
  const info: string = srcinfo(readFileSync("src-tauri/linux/PKGBUILD", "utf8").replace("pkgver=0.0.0", "pkgver=8.1.2"));
  const lines = info.split("\n");
  assert.equal(lines[0], "pkgbase = desklasso-bin");
  assert.equal(lines.at(-2), "pkgname = desklasso-bin");
  for (const line of [
    "\tpkgver = 8.1.2",
    "\tarch = x86_64",
    "\tdepends = xdotool",
    "\tdepends = xdg-desktop-portal",
    "\toptdepends = rtkit: Windows-level priority for streaming threads",
    "\treplaces = vmax-bin",
    "\toptions = !debug",
    "\tsource = Desklasso-8.1.2.deb::https://github.com/VibeXme/Desklasso/releases/download/v8.1.2/Desklasso-Linux-amd64.deb",
    "\tsha256sums = SKIP",
  ]) assert.ok(lines.includes(line), line);
  assert.equal(lines.filter((line) => line.startsWith("\tdepends = ")).length, 17);
});

test("a value that is missing stops the release", () => {
  assert.equal(fill("v{{version}}\r\n", { version: "8.0.0" }), "v8.0.0\n");
  assert.throws(() => fill("{{sha}}", {}), /sha/);
});

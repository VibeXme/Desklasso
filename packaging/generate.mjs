// Fills in the package files for a release: AUR, WinGet and Flatpak.
//   node packaging/generate.mjs <folder with the release files> [YYYY-MM-DD]
// Writes <folder>/packaging. The same input always gives the same files.
import { createHash } from "node:crypto";
import { cpSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));

export function fill(template, values) {
  return template.replaceAll("\r\n", "\n").replace(/\{\{(\w+)\}\}/g, (_, name) => {
    if (!values[name]) throw new Error(`No value for {{${name}}}`);
    return values[name];
  });
}

/** What `makepkg --printsrcinfo` prints, for a PKGBUILD of plain values and lists like ours. */
export function srcinfo(pkgbuild) {
  const values = {};
  const text = pkgbuild.replaceAll("\r\n", "\n");
  const expand = (word) => word.replace(/\$\{?(\w+)\}?/g, (_, name) => values[name]?.[0] ?? "");
  for (const [, name, list, single] of text.matchAll(/^(\w+)=(?:\(((?:'[^']*'|"[^"]*"|[^)'"])*)\)|(.*))$/gm)) {
    const words = [...(list ?? single).matchAll(/'([^']*)'|"([^"]*)"|([^\s'"]+)/g)];
    values[name] = words.map(([, plain, quoted, bare]) => plain ?? expand(quoted ?? bare));
  }
  const line = (name) => (values[name] ?? []).map((value) => `\t${name} = ${value}\n`).join("");
  const fields = ["pkgdesc", "pkgver", "pkgrel", "url", "install", "arch", "license", "makedepends", "depends",
    "optdepends", "provides", "conflicts", "replaces", "options", "source", "sha256sums"];
  return `pkgbase = ${values.pkgname[0]}\n${fields.map(line).join("")}\npkgname = ${values.pkgname[0]}\n`;
}

function main(folder, date = new Date().toISOString().slice(0, 10)) {
  const sha256 = (name) => createHash("sha256").update(readFileSync(join(folder, name))).digest("hex");
  const { version } = JSON.parse(readFileSync(join(here, "../package.json"), "utf8"));
  const values = { version, date, deb_sha256: sha256("Desklasso-Linux-amd64.deb"), setup_sha256: sha256("Desklasso-Setup.exe").toUpperCase() };
  const out = (...path) => {
    const file = join(folder, "packaging", ...path);
    mkdirSync(dirname(file), { recursive: true });
    return file;
  };

  const pkgbuild = readFileSync(join(folder, "PKGBUILD"), "utf8");
  if (!pkgbuild.includes(`pkgver=${version}\n`) || !pkgbuild.includes(values.deb_sha256)) throw new Error("PKGBUILD is for another version");
  writeFileSync(out("aur", "PKGBUILD"), pkgbuild);
  writeFileSync(out("aur", ".SRCINFO"), srcinfo(pkgbuild));
  cpSync(join(folder, "desklasso.install"), out("aur", "desklasso.install"));

  const winget = join(here, "winget/manifests");
  for (const name of readdirSync(winget)) {
    writeFileSync(out("winget", "manifests", "v", "VibeXme", "Desklasso", version, name), fill(readFileSync(join(winget, name), "utf8"), values));
  }
  for (const name of readdirSync(join(here, "flatpak"))) {
    writeFileSync(out("flatpak", name), fill(readFileSync(join(here, "flatpak", name), "utf8"), values));
  }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  if (!process.argv[2]) throw new Error("usage: node packaging/generate.mjs <folder with the release files> [YYYY-MM-DD]");
  main(process.argv[2], process.argv[3]);
}

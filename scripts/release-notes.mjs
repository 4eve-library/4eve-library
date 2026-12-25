#!/usr/bin/env node
// The GitHub release text for a version: the changelog's summary of it, the files published (read
// from the release directory), how to check them, and where the full changelog is.
//
//   node scripts/release-notes.mjs --version 1.0.0 --dist dist > notes.md
import { readdirSync, readFileSync, statSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { KINDS, REPOSITORY, classify, formatSize } from "./downloads.mjs";

const root = path.join(path.dirname(fileURLToPath(import.meta.url)), "..");
const args = process.argv.slice(2);
const opt = (f) => (args.includes(f) ? args[args.indexOf(f) + 1] : undefined);
const version = opt("--version");
const dist = opt("--dist");
// Where the files were built when GitHub Actions could not build them (no attestations then), e.g.
// "on Windows 11 and in a Debian 12 container"; the marker below tells the site's download page.
const builtLocally = opt("--built-locally");
if (!version || !dist) {
  console.error('usage: node scripts/release-notes.mjs --version X.Y.Z --dist <directory of release files> [--built-locally "on …"]');
  process.exit(2);
}

const changelog = readFileSync(path.join(root, "CHANGELOG.md"), "utf8").replace(/\r\n/g, "\n");
const heads = [...changelog.matchAll(/^## (.+)$/gm)];
const head = heads.find((h) => h[1] === version || h[1].startsWith(`${version} `));
if (!head) {
  console.error(`CHANGELOG.md has no section for ${version}`);
  process.exit(1);
}
const section = changelog.slice(head.index + head[0].length, heads[heads.indexOf(head) + 1]?.index).trim();
// The summary is the section's introduction and its first subsection (the highlights).
const subsections = [...section.matchAll(/^### .+$/gm)];
const summary = (subsections.length > 1 ? section.slice(0, subsections[1].index) : section).trim();

const files = readdirSync(dist)
  .filter((name) => statSync(path.join(dist, name)).isFile())
  .map((name) => ({ name, size: statSync(path.join(dist, name)).size }));
const { groups, other } = classify(files);
const certificate = /^(?:[0-9A-F]{2}:){31}[0-9A-F]{2}$/m.exec(readFileSync(path.join(root, "apps", "mobile", "release-certificate.txt"), "utf8"))?.[0];
const site = `https://${REPOSITORY.split("/")[0]}.github.io/${REPOSITORY.split("/")[1]}`;
const blob = `https://github.com/${REPOSITORY}/blob/v${version}`;

const lines = [summary, "", "## Downloads", ""];
for (const group of groups) {
  lines.push(`**${group.title.en}.** ${group.intro.en}`, "");
  lines.push("| File | For | Size |", "| --- | --- | --- |");
  for (const f of group.files) lines.push(`| \`${f.name}\` | ${f.kind.label.en} | ${formatSize(f.size)} |`);
  lines.push("");
}
for (const f of other) lines.push(`* \`${f.name}\` (${formatSize(f.size)})`);
if (other.length) lines.push("");
lines.push(
  `The [download page](${site}/download/) (also [in Romanian](${site}/ro/download/)) explains which file to choose. The desktop installers are not code-signed yet, so Windows SmartScreen and macOS Gatekeeper ask before the first start; the page says how to check the file and continue.`,
  "",
);
if (!files.some((f) => KINDS.some((k) => k.os === "macos" && k.re.test(f.name)))) {
  lines.push(`This version has no macOS builds; on a Mac, build it from source ([docs/BUILD.md](${blob}/docs/BUILD.md)).`, "");
}
if (certificate) lines.push(`The Android app is signed with the project's key, whose certificate SHA-256 is \`${certificate}\`.`, "");
lines.push("## Check a download", "");
if (builtLocally) {
  lines.push(
    `These files were built by the maintainer from this tag ${builtLocally}, because GitHub Actions was not available to the project when this version was published; they have no build-provenance attestations. Every file is listed in \`SHA256SUMS\`:`,
    "",
    "```sh",
    "sha256sum --check --ignore-missing SHA256SUMS      # macOS: shasum -a 256 --check --ignore-missing SHA256SUMS",
    "```",
    "",
    "On Windows: `Get-FileHash <file> -Algorithm SHA256` in PowerShell, compared with the line for that file.",
    "",
  );
} else {
  lines.push(
    "Every file was built by GitHub Actions from this tag, is listed in `SHA256SUMS` and has a build-provenance attestation:",
    "",
    "```sh",
    "sha256sum --check --ignore-missing SHA256SUMS      # macOS: shasum -a 256 --check --ignore-missing SHA256SUMS",
    `gh attestation verify <file> --repo ${REPOSITORY}`,
    "```",
    "",
  );
}
lines.push(
  `All changes in this version are in [CHANGELOG.md](${blob}/CHANGELOG.md); what was verified, how, and what was not, is in [docs/STATUS.md](${blob}/docs/STATUS.md).`,
);
if (builtLocally) lines.push("", "<!-- 4eve:built-locally -->");
process.stdout.write(`${lines.join("\n")}\n`);

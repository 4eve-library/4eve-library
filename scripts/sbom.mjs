#!/usr/bin/env node
// Software bill of materials and dependency inventory.
//
//   node scripts/sbom.mjs          write sbom/4eve-library.cdx.json and sbom/4eve-desktop.cdx.json
//                                  (CycloneDX 1.5) and docs/DEPENDENCIES.md
//   node scripts/sbom.mjs --check  fail if any of them is out of date (dependency drift)
//
// Sources: `cargo metadata --locked` and Cargo.lock for Rust (licenses as declared by each crate,
// SHA-256 of each crate archive), for the main workspace and the desktop app's own workspace;
// pnpm-lock.yaml for JavaScript (SHA-512 integrity) with licenses read from the installed
// package.json files. The script fetches nothing itself; `cargo metadata` may download manifests of
// locked crates that are missing from the local registry cache (other platforms' crates included).
// Output is deterministic: no timestamps; the serial number is derived from the content.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.join(path.dirname(fileURLToPath(import.meta.url)), "..");
const check = process.argv.includes("--check");
const PERMISSIVE = new Set(["MIT", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "BSD-1-Clause", "ISC", "0BSD", "Zlib", "Unicode-3.0", "Unicode-DFS-2016", "CC0-1.0", "MIT-0", "BSL-1.0", "Unlicense", "Apache-2.0 WITH LLVM-exception", "CDLA-Permissive-2.0", "BlueOak-1.0.0", "Python-2.0", "CC-BY-4.0"]);

// --- Rust ---------------------------------------------------------------------------------
const normalize = (expr) => (expr ?? "NOASSERTION").replace(/\s*\/\s*/g, " OR ");
/** Third-party crates and workspace members of the Cargo workspace in `dir` (its own lockfile). */
function cargoWorkspace(dir) {
  const meta = JSON.parse(execFileSync(process.env.CARGO ?? "cargo", ["metadata", "--format-version", "1", "--locked"], { cwd: dir, encoding: "utf8", maxBuffer: 64 << 20 }));
  const lock = readFileSync(path.join(dir, "Cargo.lock"), "utf8");
  const checksums = new Map();
  for (const block of lock.split("[[package]]").slice(1)) {
    const get = (k) => (new RegExp(`^${k} = "([^"]+)"`, "m").exec(block) ?? [])[1];
    if (get("checksum")) checksums.set(`${get("name")}@${get("version")}`, get("checksum"));
  }
  const workspace = new Set(meta.workspace_members);
  const crates = meta.packages
    .filter((p) => !workspace.has(p.id))
    .map((p) => ({
      ecosystem: "cargo",
      name: p.name,
      version: p.version,
      license: normalize(p.license ?? (p.license_file ? "LicenseRef-see-license-file" : null)),
      hash: checksums.get(`${p.name}@${p.version}`) ? { alg: "SHA-256", content: checksums.get(`${p.name}@${p.version}`) } : null,
    }));
  return { crates, members: meta.packages.filter((p) => workspace.has(p.id)).map((p) => p.name).sort() };
}
const { crates: rust, members } = cargoWorkspace(root);
// The desktop app is a Cargo workspace of its own (it needs the platform's web view); its installer
// also ships the CLI, which the main bill of materials covers.
const desktopDir = path.join(root, "apps", "desktop", "src-tauri");
const desktop = existsSync(path.join(desktopDir, "Cargo.lock")) ? cargoWorkspace(desktopDir) : null;

// --- JavaScript ---------------------------------------------------------------------------
const lockText = readFileSync(path.join(root, "pnpm-lock.yaml"), "utf8").replace(/\r\n/g, "\n");
const project = lockText.slice(lockText.lastIndexOf("\n---\n") >= 0 ? lockText.lastIndexOf("\n---\n") : 0);
const pkgSection = project.slice(project.indexOf("\npackages:\n"), project.indexOf("\nsnapshots:\n"));
const installed = new Map();
function scan(dir) {
  if (!existsSync(dir)) return;
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (!entry.isDirectory() || (entry.name.startsWith(".") && entry.name !== ".pnpm")) continue;
    const full = path.join(dir, entry.name);
    if (entry.name.startsWith("@")) {
      scan(full);
      continue;
    }
    const manifest = path.join(full, "package.json");
    if (existsSync(manifest)) {
      try {
        const p = JSON.parse(readFileSync(manifest, "utf8"));
        const license = typeof p.license === "string" ? p.license : p.license?.type ?? (Array.isArray(p.licenses) ? p.licenses.map((l) => l.type ?? l).join(" OR ") : null);
        if (p.name && p.version) installed.set(`${p.name}@${p.version}`, license);
      } catch {
        // an unreadable manifest is reported as NOASSERTION below
      }
    }
    scan(path.join(full, "node_modules"));
  }
}
scan(path.join(root, "node_modules"));
for (const app of ["apps", "packages"]) {
  for (const d of existsSync(path.join(root, app)) ? readdirSync(path.join(root, app)) : []) scan(path.join(root, app, d, "node_modules"));
}
// Platform-specific optional packages (an `os`, `cpu` or `libc` field in the lockfile) are installed
// only on matching machines. Their license is read where they are installed and otherwise kept from
// the committed bill of materials; the check always takes the recorded one, so neither the inventory
// nor its check depends on the platform. Names, versions and hashes are always compared.
const recorded = new Map();
try {
  for (const c of JSON.parse(readFileSync(path.join(root, "sbom", "4eve-library.cdx.json"), "utf8")).components ?? []) {
    if (c.purl?.startsWith("pkg:npm/")) recorded.set(c.purl, { license: c.licenses?.[0]?.expression, note: c.properties?.find((p) => p.name === "4eve:note")?.value });
  }
} catch {
  // no committed bill of materials yet
}
const js = [];
const entry = /^ {2}'?((?:@[^@/'\s]+\/)?[^@'\s]+)@([^'(:\s]+)'?:\s*$/gm;
const entries = [...pkgSection.matchAll(entry)];
for (const [i, m] of entries.entries()) {
  const [, name, version] = m;
  const block = pkgSection.slice(m.index, entries[i + 1]?.index ?? pkgSection.length);
  const integrity = /integrity: (sha512)-([A-Za-z0-9+/=]+)/.exec(block);
  const key = `${name}@${version}`;
  const kept = /^ {4}(?:os|cpu|libc):/m.test(block) ? recorded.get(`pkg:npm/${name.replace(/^@/, "%40")}@${version}`) : undefined;
  let license = "NOASSERTION";
  let note = "not installed on the generating machine (platform-specific optional package)";
  if (kept && (check || (!installed.has(key) && kept.license !== "NOASSERTION"))) ({ license, note } = kept);
  else if (installed.has(key)) [license, note] = [normalize(installed.get(key)), undefined];
  js.push({
    ecosystem: "npm",
    name,
    version,
    license,
    note,
    hash: integrity ? { alg: "SHA-512", content: Buffer.from(integrity[2], "base64").toString("hex") } : null,
  });
}

// --- Mobile app: its own npm lockfile, outside the pnpm workspace --------------------------
function npmLockfile(file) {
  const lock = JSON.parse(readFileSync(file, "utf8"));
  const found = new Map();
  for (const [where, p] of Object.entries(lock.packages ?? {})) {
    if (!where || p.link || !p.version) continue;
    const name = p.name ?? where.slice(where.lastIndexOf("node_modules/") + "node_modules/".length);
    const key = `${name}@${p.version}`;
    if (found.has(key)) continue;
    const integrity = /^(sha512)-(.+)$/.exec(p.integrity ?? "");
    found.set(key, {
      ecosystem: "npm",
      name,
      version: p.version,
      license: normalize(typeof p.license === "string" ? p.license : null),
      hash: integrity ? { alg: "SHA-512", content: Buffer.from(integrity[2], "base64").toString("hex") } : null,
      ...(p.dev || p.devOptional ? { note: "development only (type checking, tests)" } : {}),
    });
  }
  return [...found.values()];
}
const mobileLock = path.join(root, "apps", "mobile", "package-lock.json");
const mobile = existsSync(mobileLock) ? npmLockfile(mobileLock) : null;

// --- CycloneDX ----------------------------------------------------------------------------
const purl = (c) => (c.ecosystem === "npm" ? `pkg:npm/${c.name.replace(/^@/, "%40")}@${c.version}` : `pkg:cargo/${c.name}@${c.version}`);
const version = /^version = "([^"]+)"/m.exec(readFileSync(path.join(root, "Cargo.toml"), "utf8"))[1];
function cyclonedx(name, list, workspaceCrates, label = "4eve:workspace-crates") {
  const components = list
    .map((c) => ({
      type: "library",
      "bom-ref": purl(c),
      name: c.name,
      version: c.version,
      purl: purl(c),
      licenses: [{ expression: c.license }],
      ...(c.hash ? { hashes: [c.hash] } : {}),
      ...(c.note ? { properties: [{ name: "4eve:note", value: c.note }] } : {}),
    }))
    .sort((a, b) => a.purl.localeCompare(b.purl));
  const digest = createHash("sha256").update(JSON.stringify(components)).digest("hex");
  const uuid = `${digest.slice(0, 8)}-${digest.slice(8, 12)}-5${digest.slice(13, 16)}-${((parseInt(digest[16], 16) & 3) | 8).toString(16)}${digest.slice(17, 20)}-${digest.slice(20, 32)}`;
  const bom = {
    bomFormat: "CycloneDX",
    specVersion: "1.5",
    serialNumber: `urn:uuid:${uuid}`,
    version: 1,
    metadata: {
      tools: [{ vendor: "4Eve Library", name: "scripts/sbom.mjs", version }],
      component: {
        type: "application",
        "bom-ref": name,
        name,
        version,
        licenses: [{ expression: "Apache-2.0" }],
        properties: [{ name: label, value: workspaceCrates.join(", ") }],
      },
    },
    components,
  };
  return JSON.stringify(bom, null, 2) + "\n";
}
const bomText = cyclonedx("4eve-library", [...rust, ...js], members);

// --- Inventory ----------------------------------------------------------------------------
const countBy = (list) => [...list.reduce((m, c) => m.set(c.license, (m.get(c.license) ?? 0) + 1), new Map())].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]));
const permissive = (expr) => expr.split(/\s+OR\s+/).some((alt) => alt.replace(/[()]/g, "").split(/\s+AND\s+/).every((p) => PERMISSIVE.has(p.trim())));
const review = [...rust, ...js].filter((c) => c.license !== "NOASSERTION" && !permissive(c.license));
const desktopReview = desktop ? desktop.crates.filter((c) => c.license !== "NOASSERTION" && !permissive(c.license)) : [];
const mobileReview = mobile ? mobile.filter((c) => c.license !== "NOASSERTION" && !permissive(c.license)) : [];
const unknown = js.filter((c) => c.license === "NOASSERTION");
const directRust = Object.keys(/\[workspace\.dependencies\]([\s\S]*?)(\n\[|$)/.exec(readFileSync(path.join(root, "Cargo.toml"), "utf8"))[1].split("\n").reduce((o, l) => {
  const m = /^([A-Za-z0-9_-]+)\s*=/.exec(l.trim());
  if (m) o[m[1]] = true;
  return o;
}, {})).sort();
// The mobile app is outside the pnpm workspace, with its own npm lockfile (inventoried below).
const OWN_LOCKFILE = new Set([path.join("apps", "mobile")]);
const manifests = ["package.json", ...["apps", "packages"].flatMap((d) => (existsSync(path.join(root, d)) ? readdirSync(path.join(root, d)).filter((x) => !OWN_LOCKFILE.has(path.join(d, x))).map((x) => path.join(d, x, "package.json")) : []))].filter((f) => existsSync(path.join(root, f)));
const directJs = new Map();
for (const f of manifests) {
  const p = JSON.parse(readFileSync(path.join(root, f), "utf8"));
  for (const [kind, deps] of [["runtime", p.dependencies], ["development", p.devDependencies]]) {
    for (const [name, range] of Object.entries(deps ?? {})) if (!range.startsWith("workspace:")) directJs.set(name, { kind: directJs.get(name)?.kind === "runtime" ? "runtime" : kind, range });
  }
}
const lic = (eco, name) => [...(eco === "cargo" ? rust : js)].filter((c) => c.name === name).map((c) => `${c.version}: ${c.license}`).join("; ") || "(not resolved)";
const table = (rows) => rows.map((r) => `| ${r.join(" | ")} |`).join("\n");
const desktopSection = desktop
  ? `
## Desktop app (\`apps/desktop\`)

A Cargo workspace of its own, from \`apps/desktop/src-tauri/Cargo.lock\`; its bill of materials is
\`sbom/4eve-desktop.cdx.json\`. The installer also ships the \`4eve\` CLI and the web app's static output,
both covered above. ${desktop.crates.length} crates (all platforms in the lockfile), ${desktop.crates.filter((c) => c.hash).length} with a SHA-256 archive hash.

| License expression | Crates |
| --- | --- |
${table(countBy(desktop.crates).map(([l, n]) => [`\`${l}\``, n]))}

Crates whose declared license is not in the permissive set (compiled into the app when their platform
is targeted):

| Crate | Version | License |
| --- | --- | --- |
${desktopReview.length ? table(desktopReview.map((c) => [c.name, c.version, `\`${c.license}\``])) : "| (none) | | |"}
`
  : "";
const mobileSection = mobile
  ? `
## Mobile app (\`apps/mobile\`)

Installed with npm from its own lockfile, \`apps/mobile/package-lock.json\` (React Native needs the exact
React version its renderer was built with); its bill of materials is \`sbom/4eve-mobile.cdx.json\`.
${mobile.length} packages, ${mobile.filter((c) => c.hash).length} with SHA-512 integrity, ${mobile.filter((c) => c.note).length} used only for type checking and tests. The Android
build also downloads Gradle and Maven artifacts (the Android Gradle plugin, React Native's and
Expo's Android libraries); they are not inventoried here.

| License expression | Packages |
| --- | --- |
${table(countBy(mobile).map(([l, n]) => [`\`${l}\``, n]))}

Packages whose declared license is not in the permissive set:

| Package | Version | License |
| --- | --- | --- |
${mobileReview.length ? table(mobileReview.map((c) => [c.name, c.version, `\`${c.license}\``])) : "| (none) | | |"}
`
  : "";
const md = `# Dependency and license inventory

Generated by \`node scripts/sbom.mjs\` from \`Cargo.lock\`, \`cargo metadata\` and \`pnpm-lock.yaml\`; do not
edit by hand. \`node scripts/sbom.mjs --check\` (part of \`scripts/verify.mjs\`) fails when dependencies
change without this file and the CycloneDX bill of materials (\`sbom/4eve-library.cdx.json\`) being
regenerated. Licenses are those declared by each package; they are recorded, not verified by legal
review. The project's own code is licensed under Apache-2.0, its documentation and specifications under
CC BY 4.0 and its test vectors and fixtures under CC0 1.0 (\`REUSE.toml\`, \`docs/LICENSING.md\`).

| Ecosystem | Packages | With integrity hash |
| --- | --- | --- |
| Rust crates (all platforms in the lockfile) | ${rust.length} | ${rust.filter((c) => c.hash).length} (SHA-256 of the crate archive) |
| JavaScript packages (pnpm lockfile) | ${js.length} | ${js.filter((c) => c.hash).length} (SHA-512 integrity) |

Workspace crates (Apache-2.0): ${members.join(", ")}.

## Licenses declared

### Rust

| License expression | Crates |
| --- | --- |
${table(countBy(rust).map(([l, n]) => [`\`${l}\``, n]))}

### JavaScript

| License expression | Packages |
| --- | --- |
${table(countBy(js).map(([l, n]) => [`\`${l}\``, n]))}

## Needs attention before redistribution

Packages whose declared license is not in the permissive set used here (${[...PERMISSIVE].join(", ")}), or
that offer a permissive choice only together with other terms:

| Package | Version | License | Note |
| --- | --- | --- | --- |
${review.length ? table(review.map((c) => [`${c.ecosystem}: ${c.name}`, c.version, `\`${c.license}\``, c.name === "@fontsource-variable/source-serif-4" ? "runtime: font files in the web app; the license text ships with them" : c.ecosystem === "npm" ? "build or test tooling, not shipped" : "compiled into the binary when its platform is targeted"])) : "| (none) | | | |"}

${unknown.length} JavaScript packages in the lockfile were not installed on the machine that generated this
file (platform-specific optional binaries such as other operating systems' compilers); their licenses
are recorded as NOASSERTION. Regenerate on that platform, or read their package metadata, before
redistributing them.

## Direct dependencies

### Rust (\`[workspace.dependencies]\`)

| Crate | Resolved versions and licenses |
| --- | --- |
${table(directRust.map((n) => [n, lic("cargo", n.replace(/_/g, "-")) === "(not resolved)" ? lic("cargo", n) : lic("cargo", n.replace(/_/g, "-"))]))}

### JavaScript

| Package | Use | Resolved versions and licenses |
| --- | --- | --- |
${table([...directJs].sort((a, b) => a[0].localeCompare(b[0])).map(([n, d]) => [n, d.kind, lic("npm", n)]))}

### Python (not redistributed)

| Package | Use | Version |
| --- | --- | --- |
| cryptography | optional for \`tools/recovery/four_eve_recovery.py\` (Ed25519 signature checks); without it authenticity is reported as not checked | any maintained release |
| bagit, ocfl-py, xmlschema | development only: independent validators in \`tools/interop/check.py\` | pinned in \`tools/interop/requirements.txt\` |

The web app's static output also embeds third-party runtime assets that the build copies from these
packages: the PDF.js worker (\`pdfjs-dist\`, Apache-2.0, with its notice in \`public/vendor/pdfjs/README.txt\`)
and the Source Serif 4 font (\`@fontsource-variable/source-serif-4\`, SIL Open Font License 1.1, whose text the\nbuild copies to \`vendor/fonts/source-serif-4-OFL-1.1.txt\` beside the fonts it emits).
${desktopSection}${mobileSection}`;

const outputs = [
  [path.join(root, "sbom", "4eve-library.cdx.json"), bomText],
  [path.join(root, "docs", "DEPENDENCIES.md"), md],
  ...(desktop ? [[path.join(root, "sbom", "4eve-desktop.cdx.json"), cyclonedx("4eve-desktop", desktop.crates, desktop.members)]] : []),
  ...(mobile ? [[path.join(root, "sbom", "4eve-mobile.cdx.json"), cyclonedx("4eve-mobile", mobile, ["apps/mobile"], "4eve:project")]] : []),
];
if (check) {
  const stale = outputs.filter(([file, text]) => !existsSync(file) || readFileSync(file, "utf8").replace(/\r\n/g, "\n") !== text);
  if (stale.length) {
    console.error(`dependency inventory out of date: ${stale.map(([f]) => path.relative(root, f)).join(", ")}; run node scripts/sbom.mjs`);
    process.exit(1);
  }
  console.log(`sbom: ${rust.length} crates, ${js.length} JavaScript packages${desktop ? `, desktop ${desktop.crates.length} crates` : ""}${mobile ? `, mobile ${mobile.length} packages` : ""}; inventory current`);
} else {
  mkdirSync(path.join(root, "sbom"), { recursive: true });
  for (const [file, text] of outputs) writeFileSync(file, text);
  console.log(`sbom: ${rust.length} crates, ${js.length} JavaScript packages (${unknown.length} not installed here), ${review.length} to review${desktop ? `; desktop ${desktop.crates.length} crates, ${desktopReview.length} to review` : ""}${mobile ? `; mobile ${mobile.length} packages, ${mobileReview.length} to review` : ""}`);
}

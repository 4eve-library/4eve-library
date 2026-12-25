#!/usr/bin/env node
// Sets the release version in every manifest that declares it, or checks that they all agree.
//
//   node scripts/set-version.mjs 1.2.3           set it everywhere and refresh both Cargo.lock files
//   node scripts/set-version.mjs --check 1.2.3   exit 1, listing each file that differs (release workflow)
//
// The Android versionCode (and the iOS buildNumber, the same number) is MAJOR*10000 + MINOR*100 + PATCH,
// so MINOR and PATCH stay below 100.
import { spawnSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.join(path.dirname(fileURLToPath(import.meta.url)), "..");
const args = process.argv.slice(2);
const check = args.includes("--check");
const version = args.find((a) => !a.startsWith("--"))?.replace(/^v/, "");
const parts = /^(\d+)\.(\d+)\.(\d+)$/.exec(version ?? "");
if (!parts) {
  console.error("usage: node scripts/set-version.mjs [--check] MAJOR.MINOR.PATCH");
  process.exit(2);
}
const [major, minor, patch] = parts.slice(1).map(Number);
if (minor > 99 || patch > 99) {
  console.error("MINOR and PATCH must be below 100 (the Android versionCode encodes them in two digits each)");
  process.exit(2);
}
const versionCode = major * 10000 + minor * 100 + patch;

const read = (file) => readFileSync(path.join(root, file), "utf8");
const write = (file, text) => writeFileSync(path.join(root, file), text);

// A TOML table's `version = "..."` line, without touching any other table.
const tomlVersion = (table) => ({
  get: (text) => sectionOf(text, table).match(/^version = "([^"]*)"$/m)?.[1],
  set: (text) => {
    const section = sectionOf(text, table);
    return text.replace(section, section.replace(/^version = "[^"]*"$/m, `version = "${version}"`));
  },
});
const sectionOf = (text, table) => {
  const start = text.indexOf(`[${table}]\n`);
  if (start < 0) throw new Error(`no [${table}] table`);
  const next = text.slice(start + table.length + 3).search(/^\[/m);
  return next < 0 ? text.slice(start) : text.slice(start, start + table.length + 3 + next);
};

// JSON documents are edited as text, so their layout stays as written; parsing the result checks
// that only the intended members changed.
const json = (get, set, replace) => ({
  get: (text) => get(JSON.parse(text)),
  set: (text) => {
    const expected = JSON.parse(text);
    set(expected);
    const after = replace(text);
    if (JSON.stringify(JSON.parse(after)) !== JSON.stringify(expected)) throw new Error("unexpected JSON layout");
    return after;
  },
});
// The first `count` members named `key` (a string or a number) get `value`.
const member = (key, value, count = 1) => (text) => {
  let left = count;
  return text.replace(new RegExp(`("${key}"\\s*:\\s*)("[^"]*"|\\d+)`, "g"), (all, head) => (left-- > 0 ? head + JSON.stringify(value) : all));
};
const topVersion = json((d) => d.version, (d) => (d.version = version), member("version", version));

// Cargo.lock entries of the workspace's own packages.
const lockEntries = (names) => ({
  get: (text) => {
    const found = [...text.matchAll(/^name = "([^"]+)"\nversion = "([^"]+)"$/gm)].filter((m) => names.test(m[1])).map((m) => m[2]);
    return found.length && found.every((v) => v === found[0]) ? found[0] : found.join(", ") || undefined;
  },
});

const files = [
  ["Cargo.toml", tomlVersion("workspace.package")],
  ["apps/desktop/src-tauri/Cargo.toml", tomlVersion("package")],
  ["apps/desktop/src-tauri/tauri.conf.json", topVersion],
  ["package.json", topVersion],
  ["apps/web/package.json", topVersion],
  ["packages/i18n/package.json", topVersion],
  ["packages/contracts/package.json", topVersion],
  ["apps/mobile/package.json", topVersion],
  [
    "apps/mobile/package-lock.json",
    // The lockfile's own version, then its root package's (`packages[""]`), which comes first.
    json(
      (d) => (d.version === d.packages[""].version ? d.version : `${d.version} / ${d.packages[""].version}`),
      (d) => (d.version = d.packages[""].version = version),
      member("version", version, 2),
    ),
  ],
  [
    "apps/mobile/app.json",
    json(
      (d) =>
        d.expo.android.versionCode === versionCode && d.expo.ios.buildNumber === String(versionCode)
          ? d.expo.version
          : `${d.expo.version} (versionCode ${d.expo.android.versionCode}, buildNumber ${d.expo.ios.buildNumber})`,
      (d) => ((d.expo.version = version), (d.expo.android.versionCode = versionCode), (d.expo.ios.buildNumber = String(versionCode))),
      (text) => member("buildNumber", String(versionCode))(member("versionCode", versionCode)(member("version", version)(text))),
    ),
  ],
  [
    "tools/recovery/four_eve_recovery.py",
    {
      get: (text) => text.match(/^VERSION = "4eve-recovery-py ([^"]*)"$/m)?.[1],
      set: (text) => text.replace(/^VERSION = "4eve-recovery-py [^"]*"$/m, `VERSION = "4eve-recovery-py ${version}"`),
    },
  ],
];
const locks = [
  ["Cargo.lock", lockEntries(/^four_eve_/)],
  ["apps/desktop/src-tauri/Cargo.lock", lockEntries(/^four_eve_desktop$/)],
];

if (check) {
  const wrong = [...files, ...locks].map(([file, f]) => [file, f.get(read(file))]).filter(([, v]) => v !== version);
  for (const [file, v] of wrong) console.error(`${file}: ${v ?? "no version found"} (expected ${version})`);
  if (wrong.length) process.exit(1);
  console.log(`every manifest declares ${version}`);
  process.exit(0);
}

for (const [file, f] of files) {
  const before = read(file);
  const after = f.set(before);
  if (f.get(after) !== version) throw new Error(`${file}: could not set the version`);
  if (after !== before) {
    write(file, after);
    console.log(`${file}: ${version}`);
  }
}
const cargo = process.env.CARGO ?? "cargo";
for (const manifest of ["Cargo.toml", "apps/desktop/src-tauri/Cargo.toml"]) {
  // Only the workspace's own entries change; --offline keeps every dependency exactly as locked.
  const run = spawnSync(cargo, ["update", "--workspace", "--offline", "--manifest-path", path.join(root, manifest)], { stdio: "inherit" });
  if (run.status !== 0) {
    console.error(`cargo update failed for ${manifest}; run it again with network access`);
    process.exit(1);
  }
}
const stale = locks.map(([file, f]) => [file, f.get(read(file))]).filter(([, v]) => v !== version);
for (const [file, v] of stale) console.error(`${file}: still ${v}`);
process.exit(stale.length ? 1 : 0);

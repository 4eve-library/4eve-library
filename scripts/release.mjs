#!/usr/bin/env node
// Release artifacts for one platform: archive, checksums, bill of materials and notes.
//
//   node scripts/release.mjs --version 1.0.0 --output dist [--bin <built 4eve>] [--target <triple>]
//                            [--platform <name>] [--format tar.gz|zip] [--no-web-build]
//                            [--tuf-repo <repo> --tuf-key <targets key>]
//
// Builds (unless --bin is given) the release binary and the web app, assembles
// 4eve-<version>-<platform>/ (binary, web app, independent recovery tools, recovery guide,
// SBOM, dependency inventory, licenses, release notes), archives it (.zip on Windows, .tar.gz
// elsewhere, unless --format says otherwise), writes SHA256SUMS, and
// optionally publishes the archive to a signed update repository (TUF, `4eve dist publish`).
// Signing keys never pass through this script except the targets key path you give it.
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { cpSync, createReadStream, existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.join(path.dirname(fileURLToPath(import.meta.url)), "..");
const args = process.argv.slice(2);
const opt = (f) => (args.includes(f) ? args[args.indexOf(f) + 1] : undefined);
const version = opt("--version");
const output = path.resolve(opt("--output") ?? "dist");
const win = process.platform === "win32";
// A target triple other than the host's (for example x86_64-apple-darwin on an arm64 Mac).
const triple = opt("--target");
// Platform names follow the update client's default (Rust's OS-ARCH, for example windows-x86_64,
// macos-aarch64), so an archive's name and its update platform agree.
const hostPlatform = () => `${{ win32: "windows", darwin: "macos" }[process.platform] ?? process.platform}-${{ x64: "x86_64", arm64: "aarch64" }[process.arch] ?? process.arch}`;
const triplePlatform = (t) => `${/windows/.test(t) ? "windows" : /darwin/.test(t) ? "macos" : /linux/.test(t) ? "linux" : t.split("-")[2]}-${t.split("-")[0]}`;
const platform = opt("--platform") ?? (triple ? triplePlatform(triple) : hostPlatform());
const format = opt("--format") ?? (win ? "zip" : "tar.gz");
if (!version || !/^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/.test(version) || !["zip", "tar.gz"].includes(format)) {
  console.error("usage: node scripts/release.mjs --version X.Y.Z --output dist [--bin path] [--target triple] [--platform name] [--format tar.gz|zip] [--no-web-build] [--tuf-repo dir --tuf-key key]");
  process.exit(2);
}

function run(cmd, cmdArgs, opts = {}) {
  const r = spawnSync(cmd, cmdArgs, { stdio: "inherit", shell: win && /\.(cmd|bat)$/i.test(cmd), cwd: root, ...opts });
  if (r.status !== 0) throw new Error(`${cmd} ${cmdArgs.join(" ")} exited ${r.status ?? r.error?.message}`);
}
const sha256 = (file) =>
  new Promise((resolve, reject) => {
    const h = createHash("sha256");
    createReadStream(file).on("data", (d) => h.update(d)).on("end", () => resolve(h.digest("hex"))).on("error", reject);
  });

/** The changelog section for this version, or "Unreleased" for a development build. */
function notes() {
  const text = readFileSync(path.join(root, "CHANGELOG.md"), "utf8").replace(/\r\n/g, "\n");
  const heads = [...text.matchAll(/^## (.+)$/gm)];
  const pick = heads.find((h) => h[1].startsWith(version)) ?? heads.find((h) => h[1].startsWith("Unreleased"));
  if (!pick) return `# 4Eve Library ${version}\n\nNo changelog section found.\n`;
  const next = heads[heads.indexOf(pick) + 1];
  return `# 4Eve Library ${version} (${platform})\n\n${text.slice(pick.index, next ? next.index : undefined).trim()}\n`;
}

try {
  const fourEve = path.resolve(opt("--bin") ?? path.join(root, "target", ...(triple ? [triple] : []), "reproducible", win ? "4eve.exe" : "4eve"));
  if (!opt("--bin")) {
    // The reproducible profile and remapped path prefixes make the binary depend only on the
    // sources and toolchain (docs/BUILD.md); build from the same directory to compare results.
    const home = process.env.HOME ?? process.env.USERPROFILE ?? "";
    const remap = [[root, "/build"], [process.env.CARGO_HOME ?? path.join(home, ".cargo"), "/cargo"], [process.env.RUSTUP_HOME ?? path.join(home, ".rustup"), "/rustup"]];
    const rustflags = remap.map(([from, to]) => `--remap-path-prefix=${from}=${to}`).join(" ");
    run("cargo", ["build", "--profile", "reproducible", "--locked", "-p", "four_eve_cli", ...(triple ? ["--target", triple] : [])], { env: { ...process.env, RUSTFLAGS: rustflags } });
  }
  if (!args.includes("--no-web-build")) {
    // On Windows pnpm is an npm shim (pnpm.cmd) or, installed on its own, a native pnpm.exe.
    const shim = win && (process.env.PATH ?? "").split(path.delimiter).some((dir) => dir && existsSync(path.join(dir, "pnpm.cmd")));
    run(win ? (shim ? "pnpm.cmd" : "pnpm.exe") : "pnpm", ["--filter", "@4eve/web", "build"]);
  }
  run("node", ["scripts/sbom.mjs", "--check"]);
  const name = `4eve-${version}-${platform}`;
  const stage = path.join(output, name);
  if (existsSync(stage)) throw new Error(`${stage} already exists`);
  mkdirSync(stage, { recursive: true });
  cpSync(fourEve, path.join(stage, win ? "4eve.exe" : "4eve"));
  cpSync(path.join(root, "apps", "web", "out"), path.join(stage, "web"), { recursive: true });
  cpSync(path.join(root, "tools", "recovery"), path.join(stage, "recovery"), { recursive: true, filter: (s) => !s.includes("__pycache__") });
  cpSync(path.join(root, "sbom", "4eve-library.cdx.json"), path.join(stage, "4eve-library.cdx.json"));
  for (const doc of ["README.md", "CHANGELOG.md", "SECURITY.md", "docs/DEPENDENCIES.md", "docs/COMPATIBILITY.md", "docs/RECOVERY.md", "docs/OPERATOR.md", "docs/LICENSING.md"]) {
    cpSync(path.join(root, doc), path.join(stage, "docs", path.basename(doc)));
  }
  writeFileSync(path.join(stage, "RELEASE-NOTES.md"), notes());
  // Apache-2.0 for the software; the guides are CC BY 4.0 (REUSE.toml, docs/LICENSING.md).
  // Third-party components keep their own licenses: docs/DEPENDENCIES.md and the SBOM.
  cpSync(path.join(root, "LICENSE"), path.join(stage, "LICENSE"));
  cpSync(path.join(root, "LICENSES"), path.join(stage, "LICENSES"), { recursive: true });
  cpSync(path.join(root, "REUSE.toml"), path.join(stage, "REUSE.toml"));
  const archive = path.join(output, `${name}.${format}`);
  // bsdtar writes a zip file when -a sees the .zip suffix. On Windows it is System32's tar.exe:
  // another tar earlier on the PATH (GNU tar from Git for Windows) cannot write zip files.
  const tar = win ? path.join(process.env.SystemRoot ?? "C:\\Windows", "System32", "tar.exe") : "tar";
  run(tar, format === "zip" ? ["-a", "-cf", archive, "-C", output, name] : ["-czf", archive, "-C", output, name], { env: { ...process.env, COPYFILE_DISABLE: "1" } });
  const sums = [];
  for (const f of readdirSync(output).filter((f) => f.endsWith(".tar.gz") || f.endsWith(".zip")).sort()) sums.push(`${await sha256(path.join(output, f))}  ${f}`);
  writeFileSync(path.join(output, "SHA256SUMS"), sums.join("\n") + "\n");
  console.log(`release ${name}: ${archive}\n${sums.find((l) => l.endsWith(`${name}.${format}`))}`);
  if (opt("--tuf-repo")) {
    run(fourEve, ["dist", "publish", path.resolve(opt("--tuf-repo")), "--artifact", archive, "--version", version, "--platform", platform, "--key", path.resolve(opt("--tuf-key"))]);
    console.log("published to the signed update repository; renew its timestamp with `4eve dist refresh` on schedule");
  }
} catch (error) {
  console.error(`release: ${error.message}`);
  process.exit(1);
}

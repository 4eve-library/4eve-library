#!/usr/bin/env node
// Offline build kit: everything needed to build 4Eve Library on a machine without network
// access, apart from the Rust toolchain and Node.js themselves (their versions are recorded).
//
//   node scripts/offline-kit.mjs --output <new dir> [--no-web]   create a kit (needs network once)
//   node scripts/offline-kit.mjs --check <kit dir> [--no-web]    verify checksums, then build from
//                                                                 the kit with networking refused
//
// A kit holds: source/ (the repository without build outputs, with vendored crates and a cargo
// configuration that uses only them), pnpm-store/ (every JavaScript package in the lockfile),
// tools/pnpm-<version>.tgz (pnpm itself), BUILD-OFFLINE.md, KIT.json and SHA256SUMS.
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { cpSync, createReadStream, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const repo = path.join(path.dirname(fileURLToPath(import.meta.url)), "..");
const args = process.argv.slice(2);
const value = (flag) => (args.includes(flag) ? args[args.indexOf(flag) + 1] : undefined);
const web = !args.includes("--no-web");
const win = process.platform === "win32";
const SKIP = new Set(["target", "node_modules", ".next", "out", "test-results", "playwright-report", ".demo", "__pycache__", ".turbo"]);

function run(cmd, cmdArgs, opts = {}) {
  const shell = win && /\.(cmd|bat)$/i.test(cmd);
  const r = spawnSync(cmd, cmdArgs, { stdio: opts.capture ? "pipe" : "inherit", encoding: "utf8", shell, ...opts });
  if (r.status !== 0) {
    throw new Error(`${cmd} ${cmdArgs.join(" ")} exited ${r.status ?? r.error?.message}${opts.capture ? `: ${r.stderr}` : ""}`);
  }
  return r.stdout ?? "";
}

function files(dir, base = dir, out = []) {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) files(full, base, out);
    else if (entry.isFile()) out.push(path.relative(base, full).split(path.sep).join("/"));
  }
  return out;
}

const sha256 = (file) =>
  new Promise((resolve, reject) => {
    const h = createHash("sha256");
    createReadStream(file).on("data", (d) => h.update(d)).on("end", () => resolve(h.digest("hex"))).on("error", reject);
  });

async function checksums(kit) {
  const list = files(kit).filter((f) => f !== "SHA256SUMS").sort();
  const lines = [];
  for (const f of list) lines.push(`${await sha256(path.join(kit, f))}  ${f}`);
  return lines.join("\n") + "\n";
}

const PNPM_PLATFORMS = ["win32-x64", "linux-x64", "linux-arm64", "darwin-x64", "darwin-arm64"];
const pnpmVersion = JSON.parse(readFileSync(path.join(repo, "package.json"), "utf8")).packageManager.split("@")[1];
const rustToolchain = /channel\s*=\s*"([^"]+)"/.exec(readFileSync(path.join(repo, "rust-toolchain.toml"), "utf8"))[1];
const nodeEngines = JSON.parse(readFileSync(path.join(repo, "package.json"), "utf8")).engines.node;

async function create(out) {
  if (existsSync(out) && readdirSync(out).length) throw new Error(`${out} already exists and is not empty`);
  const source = path.join(out, "source");
  mkdirSync(source, { recursive: true });
  for (const entry of readdirSync(repo, { withFileTypes: true })) {
    if (SKIP.has(entry.name)) continue;
    cpSync(path.join(repo, entry.name), path.join(source, entry.name), {
      recursive: true,
      filter: (src) => !SKIP.has(path.basename(src)),
    });
  }
  console.log("== vendoring crates");
  run("cargo", ["vendor", "--locked", "--versioned-dirs", "--manifest-path", path.join(source, "Cargo.toml"), path.join(source, "vendor")], { capture: true });
  mkdirSync(path.join(source, ".cargo"), { recursive: true });
  writeFileSync(
    path.join(source, ".cargo", "config.toml"),
    `# Written by scripts/offline-kit.mjs: build only from the vendored crates, never the network.\n[source.crates-io]\nreplace-with = "vendored-sources"\n\n[source.vendored-sources]\ndirectory = "vendor"\n\n[net]\noffline = true\n`,
  );
  let packages = 0;
  if (web) {
    console.log("== fetching JavaScript packages");
    // Fetch the native packages of every supported platform, not only this machine's, so that the
    // kit also builds on the others (this changes the kit's copy of the settings only).
    const settings = path.join(source, "pnpm-workspace.yaml");
    writeFileSync(
      settings,
      readFileSync(settings, "utf8") +
        "\n# Added by scripts/offline-kit.mjs so that one kit builds on every supported platform.\nsupportedArchitectures:\n  os: [current, win32, linux, darwin]\n  cpu: [current, x64, arm64]\n  libc: [current, glibc]\n",
    );
    // On Windows pnpm is an npm shim (pnpm.cmd) or, installed on its own, a native pnpm.exe.
    const shim = win && (process.env.PATH ?? "").split(path.delimiter).some((dir) => dir && existsSync(path.join(dir, "pnpm.cmd")));
    const pnpm = win ? (shim ? "pnpm.cmd" : "pnpm.exe") : "pnpm";
    // pnpm also needs package metadata offline (its supply-chain checks read it): keep the metadata
    // cache in the kit, and start from empty machine state so nothing comes from this computer.
    const state = mkdtempSync(path.join(out, ".pnpm-state-"));
    const fetchEnv = { ...process.env, pnpm_config_cache_dir: path.join(out, "pnpm-cache"), pnpm_config_state_dir: state };
    run(pnpm, ["fetch", "--store-dir", path.join(out, "pnpm-store")], { cwd: source, env: fetchEnv });
    rmSync(state, { recursive: true, force: true });
    mkdirSync(path.join(out, "tools"), { recursive: true });
    // pnpm itself as standalone executables (pnpm 12 runs a native binary per platform).
    const exes = PNPM_PLATFORMS.map((p) => `@pnpm/exe.${p}@${pnpmVersion}`);
    run(win ? "npm.cmd" : "npm", ["pack", ...exes, "--pack-destination", path.join(out, "tools")], { capture: true });
    const lock = readFileSync(path.join(source, "pnpm-lock.yaml"), "utf8");
    packages = (lock.match(/^\s+resolution: /gm) ?? []).length;
  }
  const crates = readdirSync(path.join(source, "vendor")).length;
  const kit = {
    schema: "4eve.offline-kit/1",
    created: new Date().toISOString().replace(/\.\d+Z$/, "Z"),
    rust_toolchain: rustToolchain,
    node: nodeEngines,
    pnpm: pnpmVersion,
    vendored_crates: crates,
    javascript_packages: web ? packages : 0,
    web: web,
  };
  writeFileSync(path.join(out, "KIT.json"), JSON.stringify(kit, null, 2) + "\n");
  writeFileSync(
    path.join(out, "BUILD-OFFLINE.md"),
    `# Building 4Eve Library without network access\n\n` +
      `Install beforehand (not in this kit): Rust ${rustToolchain} (rustup, or the standalone installer from\n` +
      `https://forge.rust-lang.org/infra/other-installation-methods.html, checked against its published\n` +
      `signature) and Node.js ${nodeEngines}. Everything else is here: ${crates} vendored crates and${web ? ` ${packages} JavaScript\npackages` : " no JavaScript packages"}.\n\n` +
      `1. Check the kit: \`node source/scripts/offline-kit.mjs --check .\` (verifies SHA256SUMS, then builds with\n   networking refused), or compare SHA256SUMS yourself.\n` +
      `2. Rust: in \`source/\`, \`cargo build --release --locked --offline -p four_eve_cli\` (\`source/.cargo/config.toml\`\n   points cargo at \`vendor/\`). The binary is \`target/release/4eve\`.\n` +
      (web
        ? `3. Web app: unpack pnpm for your platform from \`tools/pnpm-exe.<platform>-${pnpmVersion}.tgz\` (${PNPM_PLATFORMS.join(", ")}); the\n   executable is \`package/pnpm\` (\`pnpm.exe\` on Windows). Then in \`source/\`:\n   with the environment variable \`pnpm_config_cache_dir\` set to a writable copy of \`pnpm-cache/\` (package\n   metadata that pnpm's supply-chain checks read): \`<pnpm> install --offline --frozen-lockfile --frozen-store --store-dir ../pnpm-store\`\n   and \`<pnpm> --filter @4eve/web build\` (output in \`apps/web/out\`).\n`
        : "") +
      `\nVerify what you built the same way as any release: \`4eve demo --workdir <new dir>\` and the\nrecovery tools in \`source/tools/recovery\`.\n`,
  );
  console.log("== checksums");
  writeFileSync(path.join(out, "SHA256SUMS"), await checksums(out));
  console.log(JSON.stringify(kit));
}

async function check(kit) {
  const recorded = readFileSync(path.join(kit, "SHA256SUMS"), "utf8");
  const actual = await checksums(kit);
  // Building writes target/ and node_modules; only the files that were recorded are compared.
  const now = new Map(actual.trim().split("\n").map((l) => [l.slice(66), l.slice(0, 64)]));
  const bad = recorded.trim().split("\n").filter((l) => now.get(l.slice(66)) !== l.slice(0, 64));
  if (bad.length) throw new Error(`${bad.length} file(s) differ from SHA256SUMS, for example ${bad[0].slice(66)}`);
  console.log(`== checksums: ${recorded.trim().split("\n").length} files match`);
  // Build in a scratch copy so the kit stays exactly as recorded.
  // Beside the kit rather than in the temporary directory: same disk, short paths.
  const scratch = mkdtempSync(path.join(path.dirname(kit), `.${path.basename(kit)}-check-`));
  const source = path.join(scratch, "source");
  cpSync(path.join(kit, "source"), source, { recursive: true });
  // A fresh cargo home has no registry cache, so every crate must come from vendor/.
  const env = { ...process.env, CARGO_HOME: path.join(scratch, "cargo-home"), CARGO_NET_OFFLINE: "true", CARGO_TARGET_DIR: path.join(scratch, "target") };
  const started = Date.now();
  run("cargo", ["build", "--locked", "--offline", "-p", "four_eve_cli"], { cwd: source, env });
  const bin = path.join(scratch, "target", "debug", win ? "4eve.exe" : "4eve");
  console.log(`== built ${run(bin, ["--version"], { capture: true }).trim()} offline in ${Math.round((Date.now() - started) / 1000)} s`);
  if (web && existsSync(path.join(kit, "pnpm-store"))) {
    const platform = `${process.platform}-${process.arch}`;
    const tgz = readdirSync(path.join(kit, "tools")).find((f) => f === `pnpm-exe.${platform}-${pnpmVersion}.tgz`);
    if (!tgz) throw new Error(`the kit has no pnpm executable for ${platform}`);
    run("tar", ["-xzf", path.join(kit, "tools", tgz), "-C", scratch]);
    const pnpm = path.join(scratch, "package", win ? "pnpm.exe" : "pnpm");
    cpSync(path.join(kit, "pnpm-cache"), path.join(scratch, "pnpm-cache"), { recursive: true });
    const webEnv = {
      ...process.env,
      pnpm_config_cache_dir: path.join(scratch, "pnpm-cache"),
      pnpm_config_state_dir: path.join(scratch, "pnpm-state"),
      npm_config_cache: path.join(scratch, "npm-cache"),
      CI: "1",
      NEXT_TELEMETRY_DISABLED: "1",
    };
    run(pnpm, ["install", "--offline", "--frozen-lockfile", "--frozen-store", "--store-dir", path.join(kit, "pnpm-store")], { cwd: source, env: webEnv });
    run(pnpm, ["--filter", "@4eve/web", "build"], { cwd: source, env: webEnv });
    const built = files(path.join(source, "apps", "web", "out")).length;
    console.log(`== web app built offline: ${built} files`);
  }
  rmSync(scratch, { recursive: true, force: true });
  const size = files(kit).reduce((n, f) => n + statSync(path.join(kit, f)).size, 0);
  console.log(`offline kit OK (${(size / 1e6).toFixed(0)} MB on disk after the build)`);
}

try {
  if (value("--output")) await create(path.resolve(value("--output")));
  else if (value("--check")) await check(path.resolve(value("--check")));
  else {
    console.error("usage: node scripts/offline-kit.mjs --output <new dir> [--no-web] | --check <kit dir> [--no-web]");
    process.exit(2);
  }
} catch (error) {
  console.error(`offline kit: ${error.message}`);
  process.exit(1);
}

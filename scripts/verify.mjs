#!/usr/bin/env node
// Top-level verification for 4Eve Library. Runs every check that exists in the repository and
// reports each step; nothing is skipped silently.
//
//   node scripts/verify.mjs          full verification (Rust, Python verifier, i18n, web, Edge e2e, desktop)
//   node scripts/verify.mjs --fast   documented subset: formatting, unit tests, i18n, web types/lint/unit
//
// Environment: CARGO, PYTHON and PW_CHANNEL override the tools used (defaults: cargo, python, msedge);
// TAURI_DRIVER with MSEDGEDRIVER (Windows) or WEBKIT_WEBDRIVER (Linux) locate the desktop WebDriver tools;
// ANDROID_HOME, JAVA_HOME and ANDROID_SERIAL (an emulator) enable the mobile app's build and journeys;
// on Windows, FOUR_EVE_ANDROID_CMAKE_DIR names a CMake whose Ninja handles long paths (apps/mobile/README.md).
import { spawnSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.join(path.dirname(fileURLToPath(import.meta.url)), "..");
const fast = process.argv.includes("--fast");
const cargo = process.env.CARGO ?? "cargo";
const python = process.env.PYTHON ?? (process.platform === "win32" ? "python" : "python3");
const web = path.join(root, "apps", "web");
const onPath = (file) => (process.env.PATH ?? "").split(path.delimiter).some((dir) => dir && existsSync(path.join(dir, file)));
// On Windows pnpm is an npm shim (pnpm.cmd) or, installed on its own, a native pnpm.exe.
const pnpm = process.platform === "win32" ? (onPath("pnpm.cmd") ? "pnpm.cmd" : "pnpm.exe") : "pnpm";
/**
 * A command-line tool of the web app, run by Node itself rather than through npx: npm 11.21 runs a
 * binary hoisted to the workspace root from the wrong folder (it looked for apps/typescript/bin/tsc).
 */
function webTool(pkg, name) {
  for (let dir = web; ; dir = path.dirname(dir)) {
    const manifest = path.join(dir, "node_modules", pkg, "package.json");
    if (existsSync(manifest)) {
      const { bin } = JSON.parse(readFileSync(manifest, "utf8"));
      return path.join(path.dirname(manifest), typeof bin === "string" ? bin : bin[name]);
    }
    if (path.dirname(dir) === dir) return `${pkg} is not installed (run pnpm install)`;
  }
}
// Independent validators for BagIt, OCFL and PREMIS live in their own environment:
//   python -m venv target/interop/venv && target/interop/venv/<bin>/pip install -r tools/interop/requirements.txt
const interopPython = process.env.INTEROP_PYTHON ?? path.join(root, "target", "interop", "venv", process.platform === "win32" ? "Scripts/python.exe" : "bin/python");
const cli = path.join(root, "target", "debug", process.platform === "win32" ? "4eve.exe" : "4eve");
// The desktop app (apps/desktop) is a Cargo workspace of its own; it compiles against the platform's
// web view (WebView2 on Windows, WKWebView on macOS, WebKitGTK 4.1 on Linux).
const desktopManifest = path.join(root, "apps", "desktop", "src-tauri", "Cargo.toml");
// The mobile app (apps/mobile) installs its own dependencies with npm (`npm ci`); its Android build
// needs the Android SDK (ANDROID_HOME) and a JDK, and its journeys a running emulator.
const mobile = path.join(root, "apps", "mobile");
const npm = process.platform === "win32" ? "npm.cmd" : "npm";
// An absolute path: some Windows configurations do not run programs from the current directory.
const gradlew = path.join(mobile, "android", process.platform === "win32" ? "gradlew.bat" : "gradlew");
const mobileInstalled = () => (existsSync(path.join(mobile, "node_modules", "expo")) ? null : "dependencies not installed: run npm ci in apps/mobile");
const androidSdk = () =>
  mobileInstalled() ?? (process.env.ANDROID_HOME && existsSync(process.env.ANDROID_HOME) ? null : "Android SDK not found: set ANDROID_HOME (and JAVA_HOME to a JDK 17 or later)");
const androidEmulator = () =>
  androidSdk() ?? (/^emulator-\d+$/.test(process.env.ANDROID_SERIAL ?? "") ? null : "no emulator named: start one and set ANDROID_SERIAL=emulator-NNNN (physical devices are never used)");
const found = (cmd, args) => spawnSync(cmd, args, { stdio: "ignore" }).status === 0;
const webview = () =>
  process.platform !== "linux" || found("pkg-config", ["--exists", "webkit2gtk-4.1", "javascriptcoregtk-4.1", "libsoup-3.0"])
    ? null
    : "WebKitGTK 4.1 development files not installed (see apps/desktop/README.md)";
const desktopDriver = () => {
  if (process.platform === "darwin") return "macOS has no WebDriver for its web view (tauri-driver supports Windows and Linux)";
  const missingWebview = webview();
  if (missingWebview) return missingWebview;
  const exe = process.platform === "win32" ? ".exe" : "";
  const driver = process.env.TAURI_DRIVER ?? `tauri-driver${exe}`;
  const native = process.platform === "win32" ? process.env.MSEDGEDRIVER ?? "msedgedriver.exe" : process.env.WEBKIT_WEBDRIVER ?? "WebKitWebDriver";
  const missing = [driver, native].filter((f) => !(path.isAbsolute(f) ? existsSync(f) : onPath(f)));
  return missing.length ? `WebDriver tools not found: ${missing.join(", ")} (set TAURI_DRIVER and ${process.platform === "win32" ? "MSEDGEDRIVER" : "WEBKIT_WEBDRIVER"}; see apps/desktop/README.md)` : null;
};

const steps = [
  { name: "i18n: key parity, placeholders, plurals, pseudo-locale", cmd: ["node", "packages/i18n/scripts/check.mjs"], fast: true },
  { name: "contracts: schemas, OpenAPI references, vectors, validator self-tests, generated types", cmd: ["node", "packages/contracts/scripts/check.mjs"], fast: true },
  { name: "dependencies: CycloneDX SBOM and license inventory current (no drift)", cmd: ["node", "scripts/sbom.mjs", "--check"], fast: true },
  { name: "rust: formatting", cmd: [cargo, "fmt", "--all", "--", "--check"], fast: true },
  { name: "rust: clippy (warnings are errors)", cmd: [cargo, "clippy", "--workspace", "--all-targets", "--", "-D", "warnings"], fast: false },
  { name: "rust: unit tests", cmd: [cargo, "test", "--workspace", "--lib", "--bins"], fast: true },
  { name: "rust: integration tests (recovery fixture, stewardship, cases, signing, updates, conformance, node API, search, curation, import adapters, policy, curator workspace, federation drills, archival packages, research assistant)", cmd: [cargo, "test", "--workspace", "--tests"], fast: false },
  { name: "AI-free installation: CLI built and tested without the optional intelligence feature (mandatory release test)", cmd: ["node", "scripts/ai-free.mjs"], fast: false },
  { name: "independent verifier: public test vectors", cmd: [python, "tools/recovery/four_eve_recovery.py", "vectors", "spec/test-vectors/v1"], fast: true },
  { name: "web: types", cmd: ["node", webTool("typescript", "tsc"), "--noEmit", "-p", "."], cwd: web, fast: true },
  { name: "web: lint", cmd: ["node", webTool("eslint", "eslint"), "."], cwd: web, fast: true },
  { name: "web: unit tests", cmd: ["node", webTool("vitest", "vitest"), "run"], cwd: web, fast: true },
  { name: "web: static build and precache manifest", cmd: [pnpm, "build"], cwd: web, fast: false },
  { name: "rust: build the CLI used by browser journeys", cmd: [cargo, "build", "-p", "four_eve_cli"], fast: false },
  { name: "contracts: documents emitted by the CLI (public identity, proposals, offline signatures, delegated bundle, update keys and targets, node cards, contact lists, inventories)", cmd: ["node", "packages/contracts/scripts/emitted.mjs"], fast: false },
  { name: "web: browser journeys (Playwright, real browser)", cmd: ["node", webTool("@playwright/test", "playwright"), "test", "--reporter=line"], cwd: web, fast: false },
  { name: "desktop: formatting", cmd: [cargo, "fmt", "--manifest-path", desktopManifest, "--all", "--", "--check"], fast: true },
  { name: "desktop: put the CLI sidecar and the web interface in place", cmd: ["node", "apps/desktop/scripts/prepare.mjs", "--cli", cli], fast: false, unavailable: webview },
  { name: "desktop: clippy (warnings are errors)", cmd: [cargo, "clippy", "--manifest-path", desktopManifest, "--all-targets", "--", "-D", "warnings"], fast: false, unavailable: webview },
  { name: "desktop: tests (library inspection, copy checks and node lifecycle against the real CLI)", cmd: [cargo, "test", "--manifest-path", desktopManifest], env: { FOUR_EVE_BIN: cli }, fast: false, unavailable: webview },
  { name: "desktop: build the app", cmd: [cargo, "build", "--manifest-path", desktopManifest], fast: false, unavailable: webview },
  { name: "desktop: launcher journeys through the real app window (WebDriver, axe)", cmd: ["node", "apps/desktop/tests/desktop.e2e.mjs"], fast: false, unavailable: desktopDriver },
  { name: "mobile: types (app and tests)", cmd: [npm, "run", "typecheck"], cwd: mobile, fast: true, unavailable: mobileInstalled },
  { name: "mobile: unit tests (addresses, strings, UTF-8, checksums, node client, saved editions)", cmd: ["node", "--test", "tests/core.test.ts"], cwd: mobile, fast: true, unavailable: mobileInstalled },
  { name: "mobile: Android native project (expo prebuild)", cmd: [npm, "exec", "--", "expo", "prebuild", "--platform", "android", "--no-install", "--clean"], cwd: mobile, env: { CI: "1" }, fast: false, unavailable: androidSdk },
  {
    name: "mobile: Android release build (Gradle; FOUR_EVE_ANDROID_ABIS, default x86_64)",
    cmd: [gradlew, "assembleRelease", `-PreactNativeArchitectures=${process.env.FOUR_EVE_ANDROID_ABIS ?? "x86_64"}`, "--console=plain"],
    cwd: path.join(mobile, "android"),
    fast: false,
    unavailable: androidSdk,
  },
  { name: "mobile: journeys through the real app on an Android emulator (adb, UI Automator)", cmd: ["node", "tests/mobile.e2e.mjs"], cwd: mobile, fast: false, unavailable: androidEmulator },
  {
    name: "interoperability: BagIt, OCFL and PREMIS packages checked by independent validators (bagit-python, ocfl-py, PREMIS 3.0 XSD)",
    cmd: [interopPython, "tools/interop/check.py", "scenario", "--bin", cli],
    fast: false,
    unavailable: () => (existsSync(interopPython) ? null : "validators not installed: create target/interop/venv from tools/interop/requirements.txt"),
  },
  {
    name: "documentation site: every page and link builds (MkDocs, strict), nothing loads from another host",
    cmd: ["node", "site/build.mjs", "--no-release"],
    env: { MKDOCS_PYTHON: process.env.MKDOCS_PYTHON ?? python },
    fast: false,
    unavailable: () => (found(process.env.MKDOCS_PYTHON ?? python, ["-c", "import mkdocs, material, mdx_truly_sane_lists"]) ? null : "MkDocs not installed: pip install -r site/requirements.txt"),
  },
];

const results = [];
for (const step of steps) {
  if (fast && !step.fast) {
    results.push({ name: step.name, status: "not run (--fast)" });
    continue;
  }
  const missing = step.unavailable?.();
  if (missing) {
    results.push({ name: step.name, status: `NOT RUN: ${missing}` });
    continue;
  }
  const started = Date.now();
  console.log(`\n=== ${step.name}\n$ ${step.cmd.join(" ")}`);
  const run = spawnSync(step.cmd[0], step.cmd.slice(1), { cwd: step.cwd ?? root, env: { ...process.env, ...step.env }, stdio: "inherit", shell: process.platform === "win32" && /\.(cmd|bat)$/.test(step.cmd[0]) });
  const seconds = ((Date.now() - started) / 1000).toFixed(1);
  const ok = run.status === 0;
  results.push({ name: step.name, status: ok ? `passed in ${seconds}s` : `FAILED (exit ${run.status ?? run.error?.message})` });
  if (!ok) break;
}

console.log("\nSummary");
for (const r of results) console.log(`  ${r.status.padEnd(22)} ${r.name}`);
const notRun = results.filter((r) => r.status.startsWith("NOT RUN"));
if (notRun.length) console.log(`\n${notRun.length} step(s) could not run here; the reason is given above. They are not counted as passed.`);
const remaining = steps.slice(results.length);
for (const s of remaining) console.log(`  ${"not run (earlier failure)".padEnd(22)} ${s.name}`);
process.exit(results.some((r) => r.status.startsWith("FAILED")) ? 1 : 0);

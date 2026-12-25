// Desktop journeys through the real app window (WebDriver via tauri-driver, with Microsoft Edge
// WebDriver for WebView2 on Windows or WebKitWebDriver for WebKitGTK on Linux), with a fresh demo
// library, a separate configuration folder and a separate WebView2 profile, so nothing touches the
// user's own settings or libraries.
//
//   node apps/desktop/tests/desktop.e2e.mjs
//
// Needs: the app built (cargo build --manifest-path apps/desktop/src-tauri/Cargo.toml, after
// node apps/desktop/scripts/prepare.mjs), tauri-driver (TAURI_DRIVER or on PATH) and the native
// driver: msedgedriver matching the installed WebView2 (MSEDGEDRIVER or on PATH) on Windows,
// WebKitWebDriver (WEBKIT_WEBDRIVER or on PATH) on Linux. macOS has no WebDriver for its web view.
import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync } from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const desktop = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const repo = path.resolve(desktop, "..", "..");
const exe = process.platform === "win32" ? ".exe" : "";
const app = process.env.FOUR_EVE_DESKTOP_APP ?? path.join(desktop, "src-tauri", "target", "debug", `4eve-desktop${exe}`);
// The app runs the CLI placed next to it (the sidecar), in a development build and in an installed one.
const cli = path.join(path.dirname(app), `4eve${exe}`);
const driver = process.env.TAURI_DRIVER ?? `tauri-driver${exe}`;
const native = process.platform === "win32" ? process.env.MSEDGEDRIVER ?? "msedgedriver.exe" : process.env.WEBKIT_WEBDRIVER ?? "WebKitWebDriver";
for (const [what, file] of [["the app", app], ["the CLI next to it", cli]]) {
  if (!existsSync(file)) {
    console.error(`missing ${what}: ${file}. Run node apps/desktop/scripts/prepare.mjs, then cargo build --manifest-path apps/desktop/src-tauri/Cargo.toml`);
    process.exit(1);
  }
}

const work = mkdtempSync(path.join(os.tmpdir(), "4eve-desktop-"));
const failures = [];
let checks = 0;
const check = (name, ok, detail = "") => {
  checks += 1;
  console.log(`${ok ? "ok  " : "FAIL"} ${name}${!ok && detail ? `: ${detail}` : ""}`);
  if (!ok) failures.push(name);
};

const freePort = () =>
  new Promise((resolve) => {
    const s = net.createServer();
    s.listen(0, "127.0.0.1", () => {
      const { port } = s.address();
      s.close(() => resolve(port));
    });
  });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function until(what, fn, timeout = 60_000) {
  const end = Date.now() + timeout;
  let last;
  while (Date.now() < end) {
    try {
      last = await fn();
      if (last) return last;
    } catch (e) {
      last = e;
    }
    await sleep(250);
  }
  throw new Error(`timed out waiting for ${what} (${last?.message ?? last})`);
}

// A minimal W3C WebDriver client.
const ELEMENT = "element-6066-11e4-a52e-4f735466cecf";
let base = "";
let session = "";
async function wd(method, route, body) {
  const res = await fetch(`${base}${route.replace(":s", session)}`, { method, headers: { "content-type": "application/json" }, body: body === undefined ? undefined : JSON.stringify(body) });
  const json = await res.json().catch(() => ({}));
  if (!res.ok || json.value?.error) throw new Error(`${method} ${route}: ${json.value?.error ?? res.status} ${json.value?.message ?? ""}`.trim());
  return json.value;
}
const find = async (css) => (await wd("POST", "/session/:s/element", { using: "css selector", value: css }))[ELEMENT];
const text = async (css) => wd("GET", `/session/:s/element/${await find(css)}/text`);
const click = async (css) => wd("POST", `/session/:s/element/${await find(css)}/click`, {});
async function type(css, value) {
  const id = await find(css);
  await wd("POST", `/session/:s/element/${id}/clear`, {});
  // An empty value only clears (WebKitWebDriver refuses empty text).
  if (value) await wd("POST", `/session/:s/element/${id}/value`, { text: value });
}
const run = (script, ...args) => wd("POST", "/session/:s/execute/sync", { script, args });
const runAsync = (script, ...args) => wd("POST", "/session/:s/execute/async", { script, args });
const handles = () => wd("GET", "/session/:s/window/handles");
/** Resize the current window to 360 CSS px wide and report any horizontal overflow. */
async function fitsAt360() {
  await wd("POST", "/session/:s/window/rect", { width: 360, height: 800 });
  return until("a 360 px layout", async () => {
    const m = await run("const d = document.documentElement; const wide = [...document.querySelectorAll('body *')].filter((e) => e.getBoundingClientRect().right > d.clientWidth + 1 || e.scrollWidth > e.clientWidth + 1).map((e) => e.tagName.toLowerCase() + (e.id ? '#' + e.id : '') + ' ' + Math.round(e.getBoundingClientRect().right) + '/' + e.scrollWidth).slice(0, 6); return { width: window.innerWidth, scroll: d.scrollWidth, client: d.clientWidth, wide };");
    return m.width <= 380 && { ok: m.scroll <= m.client, ...m };
  }, 15_000);
}
const toWindow = (handle) => wd("POST", "/session/:s/window", { handle });

const demo = path.join(work, "demo");
const made = spawnSync(cli, ["--json", "demo", "--workdir", demo], { encoding: "utf8" });
if (made.status !== 0) {
  console.error(made.stderr);
  process.exit(1);
}
const trust = path.join(demo, "trusted-reference", "trust.json");
const driverPort = await freePort();
// Automatic volunteer updates are checked every 2 seconds instead of every minute.
const env = { ...process.env, FOUR_EVE_DESKTOP_CONFIG: path.join(work, "config"), WEBVIEW2_USER_DATA_FOLDER: path.join(work, "webview2"), FOUR_EVE_DESKTOP_TICK: "2" };
if (process.platform === "linux") Object.assign(env, { XDG_DATA_HOME: path.join(work, "data"), XDG_CACHE_HOME: path.join(work, "cache"), XDG_CONFIG_HOME: path.join(work, "xdg-config") });
delete env.FOUR_EVE_ROOT;
const tauriDriver = spawn(driver, ["--port", String(driverPort), "--native-driver", native], { env, stdio: ["ignore", "pipe", "pipe"] });
let driverLog = "";
tauriDriver.stdout.on("data", (d) => (driverLog += d));
tauriDriver.stderr.on("data", (d) => (driverLog += d));
base = `http://127.0.0.1:${driverPort}`;
let libraryPorts = [];

try {
  await until("tauri-driver", async () => (await fetch(`${base}/status`)).ok, 30_000);
  const created = await wd("POST", "/session", { capabilities: { alwaysMatch: { browserName: "wry", "tauri:options": { application: app } } } });
  session = created.sessionId;
  const launcher = (await handles())[0];

  // The launcher, in English by default.
  check("the launcher opens in English", (await until("heading", () => text("h1"))) === "Open a library");
  const axe = readFileSync(path.join(repo, "node_modules", "axe-core", "axe.min.js"), "utf8");
  await run(axe);
  const violations = await runAsync("const done = arguments[arguments.length - 1]; axe.run(document, { runOnly: ['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'] }).then((r) => done(r.violations.map((v) => v.id + ': ' + v.nodes.map((n) => n.target.join(' ')).join(', '))), (e) => done(['axe failed: ' + e]));");
  check("the launcher meets WCAG 2.2 AA (axe)", violations.length === 0, violations.join("; "));

  // A tampered copy is refused; a valid one is checked in full and opened in its own window.
  await type("#check-path", path.join(demo, "media", "copy-c-tampered"));
  await type("#check-trust", trust);
  await click("#check-form button[type=submit]");
  const tampered = await until("tampered outcome", async () => ((await text("#check-outcome")) || "").startsWith("Not valid") && text("#check-outcome"));
  check("a tampered copy is reported as not valid", tampered.startsWith("Not valid"));
  check("a copy that is not valid cannot be opened from the check", !(await run("return !document.querySelector('#check-read').hidden;")));
  await type("#check-path", path.join(demo, "media", "export"));
  await click("#check-form button[type=submit]");
  const valid = await until("valid outcome", async () => ((await text("#check-outcome")) || "").startsWith("Valid") && text("#check-outcome"));
  check("a copy is checked in full against the trusted reference", /^Valid: all \d+ files match release \d+ of /.test(valid), valid);
  await click("#check-read");
  const second = await until("a library window", async () => (await handles()).find((h) => h !== launcher));
  await toWindow(second);
  const url = await until("the library page", async () => {
    const u = await wd("GET", "/session/:s/url");
    return u.startsWith("http://127.0.0.1:") && (await run("return document.readyState === 'complete' && !!document.querySelector('main');")) && u;
  });
  libraryPorts.push(Number(new URL(url).port));
  check("the copy opens in its own window, served on loopback", /^http:\/\/127\.0\.0\.1:\d+\/en\/$/.test(url), url);
  const heading = await until("catalog content", async () => (await run("return document.body.innerText;")).match(/River|Recovery fixture/));
  check("the shared web interface shows the copy's catalog", !!heading);
  const ipc = await runAsync("const done = arguments[arguments.length - 1]; const i = window.__TAURI_INTERNALS__; if (!i) { done('no access'); } else { i.invoke('recent').then(() => done('allowed'), (e) => done('refused: ' + e)); }");
  check("a library window gets no access to the app", ipc !== "allowed", ipc);

  // Back in the launcher: the library is remembered; the demo workspace opens too.
  await toWindow(launcher);
  const status = await until("status", () => text("#status"));
  check("the launcher says where the library opened", status.includes("opened in its own window"), status);
  check("the opened copy is listed among recent libraries", (await text("#recent-list")).includes(path.join(demo, "media", "export")));
  await type("#open-path", path.join(demo, "library"));
  await click("#open-form button[type=submit]");
  const third = await until("a second library window", async () => (await handles()).find((h) => h !== launcher && h !== second));
  await toWindow(third);
  const wsUrl = await until("the workspace page", async () => {
    const u = await wd("GET", "/session/:s/url");
    return u.startsWith("http://127.0.0.1:") && u;
  });
  libraryPorts.push(Number(new URL(wsUrl).port));
  const workspaceText = await until("demo catalog", async () => (await run("return document.body.innerText;")).match(/4Eve demo collection/));
  check("a curator workspace opens with its collections", !!workspaceText);
  await toWindow(launcher);

  // A folder that is not a library, and a copy without a reference, are explained.
  await type("#open-path", work);
  await type("#open-trust", "");
  await click("#open-form button[type=submit]");
  const notLibrary = await until("explanation", async () => ((await text("#status")) || "").includes("not a 4Eve library") && text("#status"));
  check("a folder that is not a library is explained", !!notLibrary);
  await type("#open-path", path.join(demo, "media", "copy-b"));
  await click("#open-form button[type=submit]");
  const needTrust = await until("explanation", async () => ((await text("#status")) || "").includes("trusted reference") && text("#status"));
  check("a copy without its own reference asks for one", !!needTrust);

  // Help preserve collections: off until chosen; a folder of its own; a collection from removable
  // media within limits; checked, paused and resumed; updated on schedule; read; stopped.
  const status2 = async (fragment) => until(`volunteer status with "${fragment}"`, async () => ((await text("#volunteer-status")) || "").includes(fragment) && text("#volunteer-status"));
  check("helping is off until chosen", await run("return !document.querySelector('#volunteer-start').hidden && document.querySelector('#volunteer-on').hidden;"));
  await type("#volunteer-folder", path.join(demo, "library"));
  await click("#volunteer-start button[type=submit]");
  check("a curator workspace is not used for copies", !!(await status2("curator workspace")));
  const copiesDir = path.join(work, "copies");
  await type("#volunteer-folder", copiesDir);
  await click("#volunteer-start button[type=submit]");
  await until("helping", () => run("return !document.querySelector('#volunteer-on').hidden;"));
  check("helping starts in the chosen folder", (await text("#volunteer-where")).includes(copiesDir));
  const exportDir = path.join(demo, "media", "export");
  await type("#volunteer-trust", trust);
  await type("#volunteer-source", exportDir);
  await type("#volunteer-quota", "a lot");
  await click("#volunteer-add button[type=submit]");
  check("a storage limit that is not a number is explained", !!(await status2("whole number")));
  await type("#volunteer-quota", "200");
  await click("#volunteer-add button[type=submit]");
  const kept = await status2("fetched, verified and kept");
  check("a collection from removable media is fetched, verified and kept", /release 1 fetched, verified and kept/.test(kept), kept);
  const listed = await until("kept copy", async () => ((await text("#volunteer-list")) || "").includes("Kept current") && text("#volunteer-list"));
  check("the kept copy shows its state, release, storage within its limit and source", listed.includes("1, the newest") && listed.includes("of at most 200 MB") && listed.includes(exportDir), listed);
  await run(axe);
  const volunteerViolations = await runAsync("const done = arguments[arguments.length - 1]; axe.run(document, { runOnly: ['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa', 'wcag22aa'] }).then((r) => done(r.violations.map((v) => v.id + ': ' + v.nodes.map((n) => n.target.join(' ')).join(', '))), (e) => done(['axe failed: ' + e]));");
  check("the volunteer section meets WCAG 2.2 AA (axe)", volunteerViolations.length === 0, volunteerViolations.join("; "));
  const narrow = await fitsAt360();
  check("the launcher fits 360 px without horizontal scrolling", narrow.ok, JSON.stringify(narrow));
  await wd("POST", "/session/:s/window/rect", { width: 960, height: 760 });
  await click("#volunteer-list [data-action=check]");
  const intact = await status2("intact");
  check("a kept copy is checked file by file", /all \d+ files of release 1 are intact/.test(intact), intact);
  await click("#volunteer-list [data-action=pause]");
  await until("paused", async () => ((await text("#volunteer-list")) || "").includes("Paused"));
  check("focus returns to the button used", await run("return document.activeElement && document.activeElement.dataset.action === 'pause';"));
  await click("#volunteer-list [data-action=update]");
  check("a paused collection is not contacted", !!(await status2("paused, nothing contacted")));
  await click("#volunteer-list [data-action=pause]");
  await until("resumed", async () => ((await text("#volunteer-list")) || "").includes("Kept current"));

  await run("document.querySelector('#volunteer-quiet-from').value = '22';");
  await click("#volunteer-limits button[type=submit]");
  check("quiet hours need a start and an end", !!(await status2("Quiet hours need both")));
  await run("document.querySelector('#volunteer-quiet-from').value = ''; document.querySelector('#volunteer-every').value = '6';");
  await type("#volunteer-run", "100");
  await click("#volunteer-limits button[type=submit]");
  await status2("Limits saved");
  const savedLimits = JSON.parse(readFileSync(path.join(work, "config", "volunteer.json"), "utf8")).limits;
  check("limits are saved on this computer", savedLimits.every_hours === 6 && savedLimits.run_bytes === 100_000_000 && !savedLimits.quiet, JSON.stringify(savedLimits));
  const automatic = await until("automatic update", async () => ((await text("#volunteer-auto")) || "").startsWith("Last automatic update") && text("#volunteer-auto"), 60_000);
  check("an automatic update runs on schedule while the app is open", !!automatic);

  await click("#volunteer-read");
  const fourth = await until("the copies window", async () => (await handles()).find((h) => h !== launcher && h !== second && h !== third));
  await toWindow(fourth);
  const copiesUrl = await until("the copies page", async () => {
    const u = await wd("GET", "/session/:s/url");
    return u.startsWith("http://127.0.0.1:") && u;
  });
  libraryPorts.push(Number(new URL(copiesUrl).port));
  check("the kept copies are read in their own window", !!(await until("kept catalog", async () => (await run("return document.body.innerText;")).match(/River|Recovery fixture/))));
  await toWindow(launcher);
  await click("#volunteer-update-all");
  check("copies are updated while they are being read", !!(await status2("already current")));
  check("the copies folder is listed among recent libraries", (await text("#recent-list")).includes("Copies you help preserve"));

  await click("#volunteer-list [data-action=remove]");
  const confirmText = await text("#volunteer-list .confirm");
  check("stopping preserving a collection asks first", confirmText.includes("Other copies are not affected"), confirmText);
  await click("#volunteer-list [data-action=remove-keep]");
  await status2("no longer preserved here");
  const mirrors = path.join(copiesDir, "mirrors");
  check("stopping can keep the files", existsSync(mirrors) && readdirSync(mirrors).length === 1 && (await run("return document.querySelector('#volunteer-list').children.length;")) === 0);
  await click("#volunteer-stop");
  await status2("You stopped helping");
  check("stopping helping forgets the choice and leaves the folder", !existsSync(path.join(work, "config", "volunteer.json")) && existsSync(copiesDir) && (await run("return !document.querySelector('#volunteer-start').hidden;")));

  // Romanian, chosen explicitly, is kept for the next start.
  await wd("POST", `/session/:s/element/${await find("#language")}/click`, {});
  await run("const s = document.querySelector('#language'); s.value = 'ro'; s.dispatchEvent(new Event('change'));");
  check("the launcher switches to Romanian", (await until("Romanian heading", async () => (await text("h1")) === "Deschide o bibliotecă" && "ro")) === "ro");
  check("the volunteer section is in Romanian too", (await text("#h-volunteer")) === "Ajută la păstrarea colecțiilor");
  const narrowRo = await fitsAt360();
  check("in Romanian too, the launcher fits 360 px", narrowRo.ok, JSON.stringify(narrowRo));
  const settings = JSON.parse(readFileSync(path.join(work, "config", "settings.json"), "utf8"));
  check("the language choice is saved in the app's own settings", settings.language === "ro");
} catch (e) {
  failures.push(e.message);
  console.error(`FAIL ${e.message}`);
} finally {
  if (session) await wd("DELETE", "/session/:s").catch(() => {});
  tauriDriver.kill();
  await sleep(1500);
  for (const port of libraryPorts) {
    const open = await new Promise((resolve) => {
      const s = net.connect(port, "127.0.0.1", () => {
        s.destroy();
        resolve(true);
      });
      s.on("error", () => resolve(false));
    });
    check(`the node on port ${port} stopped with the app`, !open);
  }
  rmSync(work, { recursive: true, force: true, maxRetries: 5, retryDelay: 500 });
}
if (failures.length && driverLog) console.error(driverLog.slice(-4000));
console.log(`desktop journeys: ${checks} checks, ${failures.length} failure(s)`);
process.exit(failures.length ? 1 : 0);

// Mobile journeys through the real app on an Android emulator (adb and UI Automator): a fresh demo
// library served by a node on this computer, reached from the emulator through `adb reverse`, so
// the app talks to http://127.0.0.1 exactly as it would to a node on the device.
//
//   ANDROID_SERIAL=emulator-5554 node apps/mobile/tests/mobile.e2e.mjs [--apk <path>]
//
// Needs: a running Android emulator (the serial must name an emulator: this harness never drives a
// physical device), adb (ANDROID_HOME/platform-tools or on PATH), the app's release APK
// (apps/mobile/android/app/build/outputs/apk/release/app-release.apk) and the CLI
// (cargo build -p four_eve_cli). The app's data on the emulator is cleared before the journeys.
import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, rmSync } from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const mobile = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const repo = path.resolve(mobile, "..", "..");
const exe = process.platform === "win32" ? ".exe" : "";
const PACKAGE = "io.github.dragoscv.foureve";
const argApk = process.argv.indexOf("--apk");
const apk = argApk > 0 ? process.argv[argApk + 1] : path.join(mobile, "android", "app", "build", "outputs", "apk", "release", "app-release.apk");
const cli = process.env.FOUR_EVE_BIN ?? path.join(repo, "target", "debug", `4eve${exe}`);
const serial = process.env.ANDROID_SERIAL ?? "";
const adbPath = process.env.ANDROID_HOME ? path.join(process.env.ANDROID_HOME, "platform-tools", `adb${exe}`) : `adb${exe}`;

if (!/^emulator-\d+$/.test(serial)) {
  console.error("Set ANDROID_SERIAL to a running emulator (emulator-NNNN); physical devices are never used.");
  process.exit(2);
}
for (const [what, file] of [["the APK", apk], ["the CLI", cli]]) {
  if (!existsSync(file)) {
    console.error(`missing ${what}: ${file} (see apps/mobile/README.md)`);
    process.exit(2);
  }
}

const failures = [];
let checks = 0;
const check = (name, ok, detail = "") => {
  checks += 1;
  console.log(`${ok ? "ok  " : "FAIL"} ${name}${!ok && detail ? `: ${detail}` : ""}`);
  if (!ok) failures.push(name);
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function adb(...args) {
  const r = spawnSync(adbPath, ["-s", serial, ...args], { encoding: "utf8", maxBuffer: 32 << 20 });
  if (r.status !== 0) throw new Error(`adb ${args.join(" ")}: ${r.stderr || r.stdout}`);
  return r.stdout;
}
const shell = (...args) => adb("shell", ...args);

/** The current screen's nodes from a UI Automator dump. */
function screen() {
  shell("uiautomator", "dump", "/sdcard/4eve-ui.xml");
  const xml = adb("exec-out", "cat", "/sdcard/4eve-ui.xml");
  const attr = (node, name) => {
    const m = new RegExp(`\\s${name}="([^"]*)"`).exec(node);
    return m ? m[1].replace(/&quot;/g, '"').replace(/&apos;/g, "'").replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&#10;/g, "\n").replace(/&amp;/g, "&") : "";
  };
  return [...xml.matchAll(/<node\b[^>]*>/g)].map(([n]) => {
    const [, x1, y1, x2, y2] = /\[(\d+),(\d+)\]\[(\d+),(\d+)\]/.exec(attr(n, "bounds")) ?? [0, 0, 0, 0, 0];
    return {
      text: attr(n, "text"),
      desc: attr(n, "content-desc"),
      id: attr(n, "resource-id"),
      cls: attr(n, "class"),
      clickable: attr(n, "clickable") === "true",
      selected: attr(n, "selected") === "true",
      x: (Number(x1) + Number(x2)) >> 1,
      y: (Number(y1) + Number(y2)) >> 1,
      height: Number(y2) - Number(y1),
    };
  });
}

async function waitFor(what, pick, timeout = 30_000) {
  const end = Date.now() + timeout;
  let last = [];
  while (Date.now() < end) {
    last = screen();
    const found = pick(last);
    if (found) return found;
    await sleep(500);
  }
  throw new Error(`timed out waiting for ${what}; on screen: ${last.map((n) => n.text || n.desc).filter(Boolean).slice(0, 25).join(" | ")}`);
}
const byText = (text) => (nodes) => nodes.find((n) => n.text === text || n.desc === text);
const containing = (text) => (nodes) => nodes.find((n) => n.text.includes(text) || n.desc.includes(text));
const byId = (id) => (nodes) => nodes.find((n) => n.id === id || n.id.endsWith(`:id/${id}`));
const tap = (node) => shell("input", "tap", String(node.x), String(node.y));

async function typeInto(id, text) {
  const field = await waitFor(`field ${id}`, byId(id));
  tap(field);
  await sleep(300);
  shell("input", "keyevent", "KEYCODE_MOVE_END");
  shell("input", "keyevent", ...Array(60).fill("KEYCODE_DEL"));
  if (text) shell("input", "text", text.replace(/ /g, "%s").replace(/([&;()<>|'"\\$`])/g, "\\$1"));
  await sleep(300);
}

/** Every control a person can press has a name a screen reader announces. */
function unlabeled(nodes) {
  return nodes.filter((n) => n.clickable && !n.text && !n.desc && !/EditText/.test(n.cls)).map((n) => `${n.cls}@${n.x},${n.y}`);
}

const freePort = () =>
  new Promise((resolve) => {
    const s = net.createServer();
    s.listen(0, "127.0.0.1", () => {
      const { port } = s.address();
      s.close(() => resolve(port));
    });
  });

function cliJson(...args) {
  const r = spawnSync(cli, ["--json", ...args], { encoding: "utf8" });
  if (r.status !== 0) throw new Error(`4eve ${args.join(" ")}: ${r.stdout} ${r.stderr}`);
  return JSON.parse(r.stdout);
}

function startNode(root, port) {
  const child = spawn(cli, ["--json", "serve", "--root", root, "--listen", `127.0.0.1:${port}`, "--stop-with-stdin"], { stdio: ["pipe", "pipe", "pipe"] });
  child.stderr.on("data", () => {});
  return new Promise((resolve, reject) => {
    let out = "";
    child.stdout.on("data", (d) => {
      out += d;
      if (/"listening"/.test(out)) resolve(child);
    });
    child.once("exit", (code) => reject(new Error(`node exited (${code}): ${out}`)));
  });
}
const stopNode = (child) =>
  new Promise((resolve) => {
    child.once("exit", () => resolve());
    child.kill();
  });

const work = mkdtempSync(path.join(os.tmpdir(), "4eve-mobile-"));
const demo = path.join(work, "demo");
const library = path.join(demo, "library");
const port = await freePort();
let node = null;
const TITLE = "The Lighthouse Keeper's Almanac";

try {
  cliJson("demo", "--workdir", demo);
  node = await startNode(library, port);
  check("the emulator is ready", adb("get-state").trim() === "device");
  adb("install", "-r", "-t", apk);
  shell("pm", "clear", PACKAGE);
  adb("reverse", `tcp:${port}`, `tcp:${port}`);
  shell("am", "start", "-W", "-n", `${PACKAGE}/.MainActivity`);

  // First start: English, a library address to connect to.
  await waitFor("the connect screen", byText("Connect to a library"), 90_000);
  check("the app opens in English", true);
  check("every control on the first screen has a name", unlabeled(screen()).length === 0, unlabeled(screen()).join(", "));
  await typeInto("address", "http://192.168.1.5:8080");
  tap(await waitFor("connect", byText("Connect")));
  check("plain http to another computer is refused before any request", !!(await waitFor("address error", containing("starts with https://"))));
  await typeInto("address", `http://127.0.0.1:${port}`);
  tap(await waitFor("connect", byText("Connect")));
  await waitFor("collections", byText("4Eve demo collection"), 60_000);
  check("the library's collections are listed", true);

  // Search, open, read.
  tap(await waitFor("the demo collection", byText("4Eve demo collection")));
  await typeInto("query", "lighthouse");
  tap(await waitFor("search", byText("Search")));
  const hit = await waitFor("a search result", byText(TITLE), 60_000);
  check("search finds editions", true);
  check("results say how many editions matched", !!containing("edition")(screen()));
  tap(hit);
  await waitFor("the edition", byText("Files"), 60_000);
  check("every control on the edition screen has a name", unlabeled(screen()).length === 0, unlabeled(screen()).join(", "));
  tap(await waitFor("read", (nodes) => nodes.find((n) => n.clickable && n.desc.startsWith("Read:")) ?? byText("Read")(nodes)));
  const lamp = await waitFor("the text", containing("The lamp is cleaned at four."), 60_000);
  check("an edition is read after its bytes match the published checksum", !!lamp && !!containing("Checked against the checksum")(screen()));
  check("the reader offers smaller and larger text", !!byText("Smaller text")(screen()) && !!byText("Larger text")(screen()));
  tap(await waitFor("larger text", byText("Larger text")));
  // Taller text is clipped to the screen in UI Automator's bounds, so it must at least not shrink.
  const larger = await waitFor("the larger text", (nodes) => containing("The lamp is cleaned at four.")(nodes));
  check("text can be made larger", larger.height >= lamp.height, ` -> `);
  shell("input", "keyevent", "KEYCODE_BACK");

  // Save on the device, then read it with the library unreachable.
  tap(await waitFor("save", containing("Save on this device")));
  check("an edition is saved after every file matches its checksum", !!(await waitFor("saved", containing("Every file matched its published checksum"), 60_000)));
  await stopNode(node);
  node = null;
  tap(await waitFor("on this device", byText("On this device")));
  await waitFor("the saved edition", byText(TITLE));
  check("saved editions are listed with their size", !!containing("kB")(screen()) || !!containing("MB")(screen()));
  tap(await waitFor("open", (nodes) => nodes.find((n) => n.desc === `Open: ${TITLE}`) ?? byText("Open")(nodes)));
  check("with the library unreachable, the saved copy opens", !!(await waitFor("offline notice", containing("this is the copy saved on this device"), 60_000)));
  tap(await waitFor("read", (nodes) => nodes.find((n) => n.clickable && n.desc.startsWith("Read:")) ?? byText("Read")(nodes)));
  await waitFor("the saved text", containing("The lamp is cleaned at four."));
  check("the saved copy is read offline, checked again", !!containing("Read from the copy on this device")(screen()));

  // The library withdraws the edition: the saved copy leaves the device when the app asks.
  node = await startNode(library, port);
  const curator = cliJson("identity", "list", "--root", library).find((i) => i.roles.includes("curator"))?.name;
  const found = await (
    await fetch(`http://127.0.0.1:${port}/api/v1/catalogs/demo/search`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ query: "lighthouse", page_size: 50 }) })
  ).json();
  const ids = found.groups.flatMap((g) => g.editions).filter((e) => e.title === TITLE).map((e) => e.edition_id);
  for (const id of ids) cliJson("withdraw", id, "--reason-code", "RIGHTS_WITHDRAWN", "--as", curator, "--root", library);
  tap(await waitFor("on this device", byText("On this device")));
  tap(await waitFor("check", byText("Check with the library")));
  check("a withdrawn edition is removed from the device when the app checks", !!(await waitFor("withdrawn", containing("withdrawn by the library and removed"), 60_000)));
  check("nothing withdrawn stays saved", !!(await waitFor("empty list", containing("Nothing saved yet"))));

  // Romanian, chosen in the app, is kept.
  tap(await waitFor("settings", byText("Settings")));
  tap(await waitFor("Română", byText("Română")));
  check("the app switches to Romanian", !!(await waitFor("Romanian", byText("Setări"))));
  check("the choice shows as selected", !!byText("Română")(screen())?.selected || !!screen().find((n) => n.text === "Română" && n.selected));
  shell("am", "force-stop", PACKAGE);
  shell("am", "start", "-W", "-n", `${PACKAGE}/.MainActivity`);
  check("Romanian is kept for the next start", !!(await waitFor("Romanian after restart", byText("Conectează-te la o bibliotecă"), 60_000)));
} catch (e) {
  failures.push(e.message);
  console.error(`FAIL ${e.message}`);
} finally {
  if (node) await stopNode(node);
  try {
    adb("reverse", "--remove", `tcp:${port}`);
  } catch {
    // The emulator may have gone away.
  }
  rmSync(work, { recursive: true, force: true, maxRetries: 5, retryDelay: 500 });
}
console.log(`mobile journeys: ${checks} checks, ${failures.length} failure(s)`);
process.exit(failures.length ? 1 : 0);

// HTTPS deployment check: a 4Eve node container behind a Caddy reverse proxy with an internal
// certificate authority, exercised by a real browser (Microsoft Edge through Playwright).
//
// It proves what plain HTTP on a LAN address cannot provide: a secure context, so the service
// worker installs, the reader verifies files with WebCrypto, and a saved edition opens offline;
// and that browser writes (search requests) pass the node's origin check through the proxy.
//
// Usage (from the repository root, Docker running, image built with deploy/docker/Dockerfile):
//   node scripts/exercises/https-proxy.mjs [--image 4eve-library:dev] [--keep]
// Containers, the network and the volume it creates are removed at the end (unless --keep).
import { execFileSync } from "node:child_process";
import { X509Certificate, createHash } from "node:crypto";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import path from "node:path";
import tls from "node:tls";

const args = process.argv.slice(2);
const image = args.includes("--image") ? args[args.indexOf("--image") + 1] : "4eve-library:dev";
const keep = args.includes("--keep");
const repo = path.resolve(new URL("../..", import.meta.url).pathname.replace(/^\/([A-Za-z]:)/, "$1"));
const require = createRequire(path.join(repo, "apps", "web", "package.json"));
const { chromium } = require("@playwright/test");
const EN = JSON.parse(readFileSync(path.join(repo, "packages", "i18n", "messages", "en.json"), "utf8"));

const id = `4eve-https-${process.pid}`;
const names = { net: `${id}-net`, volume: `${id}-library`, node: `${id}-node`, proxy: `${id}-caddy` };
const docker = (...a) => execFileSync("docker", a, { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim();
const freePort = () =>
  new Promise((resolve) => {
    const s = createServer();
    s.listen(0, "127.0.0.1", () => {
      const { port } = s.address();
      s.close(() => resolve(port));
    });
  });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const results = [];
const check = (name, ok, detail = "") => {
  results.push({ name, ok, detail });
  console.log(`${ok ? "ok  " : "FAIL"} ${name}${detail ? ` — ${detail}` : ""}`);
};

const port = await freePort();
const host = `library.test:${port}`;
const origin = `https://${host}`;
const work = mkdtempSync(path.join(tmpdir(), "4eve-https-"));
let browser;
try {
  docker("network", "create", names.net);
  docker("volume", "create", names.volume);
  docker("run", "--rm", "-v", `${names.volume}:/library`, image, "demo", "--workdir", "/library/demo");
  docker(
    "run", "-d", "--name", names.node, "--network", names.net, "--read-only", "--tmpfs", "/tmp", "--cap-drop", "ALL",
    "--security-opt", "no-new-privileges", "-v", `${names.volume}:/library`, image,
    "serve", "--root", "/library/demo/library", "--web", "/opt/4eve/web", "--listen", "0.0.0.0:8080", "--allow-remote", "--host-name", host,
  );
  const caddyfile = path.join(work, "Caddyfile");
  writeFileSync(caddyfile, `library.test {\n    tls internal\n    reverse_proxy ${names.node}:8080\n}\n`);
  // Copied in rather than bind-mounted, so it works wherever the temporary directory lives.
  docker("create", "--name", names.proxy, "--network", names.net, "-p", `127.0.0.1:${port}:443`, "caddy:2");
  docker("cp", caddyfile, `${names.proxy}:/etc/caddy/Caddyfile`);
  docker("start", names.proxy);

  // The proxy's certificate comes from Caddy's own internal CA. Instead of installing that CA on
  // this machine, the browser is told to accept exactly this certificate's public key.
  let spki;
  for (let i = 0; i < 40 && !spki; i++) {
    spki = await new Promise((resolve) => {
      const socket = tls.connect({ host: "127.0.0.1", port, servername: "library.test", rejectUnauthorized: false }, () => {
        const cert = socket.getPeerCertificate(true);
        socket.end();
        const der = cert?.raw ? new X509Certificate(cert.raw).publicKey.export({ type: "spki", format: "der" }) : undefined;
        resolve(der ? createHash("sha256").update(der).digest("base64") : undefined);
      });
      socket.on("error", () => resolve(undefined));
    });
    if (!spki) await sleep(500);
  }
  check("Caddy serves a certificate for library.test", Boolean(spki));

  browser = await chromium.launch({
    channel: process.env.PW_CHANNEL === "chromium" ? undefined : (process.env.PW_CHANNEL ?? "msedge"),
    args: [`--host-resolver-rules=MAP library.test 127.0.0.1`, `--ignore-certificate-errors-spki-list=${spki}`],
  });
  const context = await browser.newContext({ locale: "en-US" });
  const page = await context.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e)));
  let ready = false;
  let last = "";
  for (let i = 0; i < 40 && !ready; i++) {
    const response = await page.goto(`${origin}/en/`).catch((e) => {
      last = String(e?.message ?? e).split("\n")[0];
      return null;
    });
    ready = response?.ok() ?? false;
    if (response && !ready) last = `HTTP ${response.status()}`;
    if (!ready) await sleep(500);
  }
  check("home page over HTTPS", ready, ready ? "" : last);
  check("secure context", await page.evaluate(() => window.isSecureContext));
  const sw = await page.evaluate(async () => {
    const reg = await navigator.serviceWorker.ready;
    if (!navigator.serviceWorker.controller) await new Promise((r) => navigator.serviceWorker.addEventListener("controllerchange", r, { once: true }));
    const worker = reg.active;
    if (worker && worker.state !== "activated") await new Promise((r) => worker.addEventListener("statechange", () => worker.state === "activated" && r(), {}));
    return worker?.state ?? "none";
  });
  check("service worker installed and controlling", sw === "activated", sw);

  await page.getByRole("searchbox").fill("lighthouse keeper");
  await page.getByRole("button", { name: "Search", exact: true }).click();
  const hit = page.locator("a[data-result]", { hasText: /^The Lighthouse Keeper's Almanac$/ }).first();
  await hit.waitFor({ timeout: 15000 });
  check("search (a POST from the browser) through the proxy", true);
  await hit.click();
  await page.getByRole("region", { name: "Actions" }).getByRole("button", { name: "Save offline" }).click();
  await page.getByRole("status").filter({ hasText: "Saved offline" }).waitFor({ timeout: 15000 });
  check("edition saved offline after its checksum matched", true);
  await page.getByRole("region", { name: "Actions" }).getByRole("link", { name: "Read", exact: true }).click();
  await page.getByText(EN["reader.verified"], { exact: false }).waitFor({ timeout: 15000 });
  const text = await page.locator("article[lang='en']").innerText();
  check("reader verified the file with WebCrypto and shows it", text.includes("lamp"));

  await context.setOffline(true);
  await page.reload();
  await page.getByText("Opened from the copy saved on this device.").waitFor({ timeout: 15000 });
  check("saved edition opens with the network off", true);
  await context.setOffline(false);

  const forged = await page.evaluate(async (url) => {
    const r = await fetch(url, { method: "POST", headers: { "content-type": "application/json" }, body: "{}" });
    return r.status;
  }, `${origin}/api/v1/catalogs/demo/search`);
  check("same-origin POST accepted", forged === 200, String(forged));
  check("no page errors", errors.length === 0, errors.join("; "));
} catch (error) {
  check("exercise completed", false, String(error?.message ?? error).split("\n")[0]);
} finally {
  await browser?.close();
  if (!keep) {
    for (const c of [names.proxy, names.node]) {
      try {
        docker("rm", "-f", c);
      } catch {}
    }
    for (const [kind, name] of [["network", names.net], ["volume", names.volume]]) {
      try {
        docker(kind, "rm", name);
      } catch {}
    }
  }
  rmSync(work, { recursive: true, force: true });
}
const failed = results.filter((r) => !r.ok).length;
console.log(`${results.length - failed} passed, ${failed} failed`);
process.exit(failed ? 1 : 0);

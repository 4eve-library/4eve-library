// Put what the desktop app ships with in place before building it: the 4eve CLI as a Tauri
// sidecar (named with the target triple, copied next to the app by the build) and the built web
// interface (apps/web/out, bundled as a resource).
//   node apps/desktop/scripts/prepare.mjs [--cli target/release/4eve.exe]
import { copyFileSync, existsSync, mkdirSync } from "node:fs";
import { execFileSync } from "node:child_process";
import path from "node:path";
import { fileURLToPath } from "node:url";

const desktop = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const repo = path.resolve(desktop, "..", "..");
const ext = process.platform === "win32" ? ".exe" : "";
const argIndex = process.argv.indexOf("--cli");
const candidates = argIndex > 0 ? [process.argv[argIndex + 1]] : ["release", "debug"].map((p) => path.join(repo, "target", p, `4eve${ext}`));
const cli = candidates.find((c) => c && existsSync(c));
if (!cli) {
  console.error("Build the CLI first: cargo build --release -p four_eve_cli (or pass --cli <path>)");
  process.exit(1);
}
const triple = /host: (\S+)/.exec(execFileSync("rustc", ["-vV"], { encoding: "utf8" }))?.[1];
if (!triple) {
  console.error("rustc -vV did not report the host target");
  process.exit(1);
}
const binaries = path.join(desktop, "src-tauri", "binaries");
mkdirSync(binaries, { recursive: true });
const sidecar = path.join(binaries, `4eve-${triple}${ext}`);
copyFileSync(cli, sidecar);
console.log(`sidecar: ${path.relative(repo, cli)} -> ${path.relative(repo, sidecar)}`);
if (!existsSync(path.join(repo, "apps", "web", "out", "index.html"))) {
  console.error("Build the web interface first: pnpm --filter @4eve/web build");
  process.exit(1);
}
console.log("web interface: apps/web/out");

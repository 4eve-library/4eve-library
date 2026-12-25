// After `next build`: list the exported application shell and inject it into out/sw.js.
// The cache version is the SHA-256 of the listed files, so any change installs a new shell.
import { createHash } from "node:crypto";
import { readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { flattenSegmentFiles } from "./export-fixes.mjs";

const out = path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "out");
const flattened = flattenSegmentFiles(out);
console.log(`segment files flattened: ${flattened}`);
const files = [];
const walk = (dir) => {
  for (const name of readdirSync(dir)) {
    const full = path.join(dir, name);
    if (statSync(full).isDirectory()) walk(full);
    else files.push(full);
  }
};
walk(out);

const rel = (f) => "/" + path.relative(out, f).split(path.sep).join("/");
// The pseudo-locale is a testing aid and is never cached for offline use.
const list = files
  .map(rel)
  .filter((p) => p !== "/sw.js" && !p.startsWith("/en-XA/") && !p.endsWith(".map") && !p.endsWith("/README.txt") && !/\/__next\.[^/]*\//.test(p))
  .sort();
const hash = createHash("sha256");
for (const p of list) hash.update(p).update("\0").update(readFileSync(path.join(out, p))).update("\0");
const version = hash.digest("hex").slice(0, 16);
const swPath = path.join(out, "sw.js");
const sw = readFileSync(swPath, "utf8");
if (!sw.includes("__PRECACHE_VERSION__") || !sw.includes("/* __PRECACHE_LIST__ */ []")) throw new Error("sw.js placeholders not found");
writeFileSync(swPath, sw.replace("__PRECACHE_VERSION__", version).replace("/* __PRECACHE_LIST__ */ []", JSON.stringify(list)));
const bytes = list.reduce((n, p) => n + statSync(path.join(out, p)).size, 0);
writeFileSync(path.join(out, "precache-manifest.json"), JSON.stringify({ version, files: list.length, bytes }, null, 2) + "\n");
console.log(`precache: ${list.length} files, ${(bytes / 1e6).toFixed(2)} MB, version ${version}`);

// Copy third-party runtime assets into public/vendor so they are served from the node's own
// origin (no CDN). Runs before `next build` and `next dev`.
import { copyFileSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const require = createRequire(import.meta.url);
const pdfRoot = path.dirname(require.resolve("pdfjs-dist/package.json"));
const target = path.join(here, "..", "public", "vendor", "pdfjs");
mkdirSync(target, { recursive: true });
copyFileSync(path.join(pdfRoot, "build", "pdf.worker.min.mjs"), path.join(target, "pdf.worker.min.mjs"));
const version = JSON.parse(readFileSync(path.join(pdfRoot, "package.json"), "utf8")).version;
writeFileSync(
  path.join(target, "README.txt"),
  `pdf.worker.min.mjs from pdfjs-dist ${version} (Mozilla PDF.js), Apache License 2.0.\nhttps://github.com/mozilla/pdf.js\nCopied by apps/web/scripts/prepare-assets.mjs; do not edit.\n`,
);
console.log(`prepared pdf.js ${version} worker`);

// The SIL Open Font License requires its text to travel with the font files the build emits.
const fontRoot = path.dirname(require.resolve("@fontsource-variable/source-serif-4/package.json"));
const fontTarget = path.join(here, "..", "public", "vendor", "fonts");
mkdirSync(fontTarget, { recursive: true });
copyFileSync(path.join(fontRoot, "LICENSE"), path.join(fontTarget, "source-serif-4-OFL-1.1.txt"));
const fontVersion = JSON.parse(readFileSync(path.join(fontRoot, "package.json"), "utf8")).version;
console.log(`copied the Source Serif 4 license (fontsource ${fontVersion})`);

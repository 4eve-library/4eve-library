// Rasterize the 4Eve icon (apps/web/public/icons/icon.svg) for the desktop app: PNG sizes and a
// Windows .ico with PNG-compressed images. Run after changing the icon:
//   node apps/desktop/scripts/icons.mjs        (uses the locally installed Edge, like the web app)
import { readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "@playwright/test";

const here = path.dirname(fileURLToPath(import.meta.url));
const svg = readFileSync(path.join(here, "..", "..", "web", "public", "icons", "icon.svg"), "utf8");
const out = path.join(here, "..", "src-tauri", "icons");

const browser = await chromium.launch({ channel: process.env.PW_CHANNEL ?? "msedge" });
const page = await browser.newPage();
async function render(size) {
  await page.setViewportSize({ width: size, height: size });
  await page.setContent(`<html><body style="margin:0;background:transparent">${svg.replace("<svg ", `<svg style="display:block;width:${size}px;height:${size}px" `)}</body></html>`);
  return page.screenshot({ omitBackground: true, clip: { x: 0, y: 0, width: size, height: size } });
}

for (const [size, name] of [[32, "32x32.png"], [128, "128x128.png"], [256, "128x128@2x.png"], [512, "icon.png"]]) {
  writeFileSync(path.join(out, name), await render(size));
  console.log(`wrote ${name}`);
}

// ICO: header, one directory entry per image, then the PNG data (supported since Windows Vista).
const sizes = [16, 24, 32, 48, 64, 128, 256];
const images = [];
for (const size of sizes) images.push(await render(size));
const header = Buffer.alloc(6);
header.writeUInt16LE(0, 0);
header.writeUInt16LE(1, 2);
header.writeUInt16LE(sizes.length, 4);
const entries = [];
let offset = 6 + 16 * sizes.length;
sizes.forEach((size, i) => {
  const entry = Buffer.alloc(16);
  entry.writeUInt8(size >= 256 ? 0 : size, 0);
  entry.writeUInt8(size >= 256 ? 0 : size, 1);
  entry.writeUInt8(0, 2);
  entry.writeUInt8(0, 3);
  entry.writeUInt16LE(1, 4);
  entry.writeUInt16LE(32, 6);
  entry.writeUInt32LE(images[i].length, 8);
  entry.writeUInt32LE(offset, 12);
  offset += images[i].length;
  entries.push(entry);
});
writeFileSync(path.join(out, "icon.ico"), Buffer.concat([header, ...entries, ...images]));
console.log(`wrote icon.ico (${sizes.join(", ")} px)`);
await browser.close();

// Rasterize the SVG icons into the PNG sizes required by install prompts. Run manually after
// changing public/icons/*.svg: `node scripts/icons.mjs` (uses the locally installed Edge).
import { readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "@playwright/test";

const icons = path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "public", "icons");
const browser = await chromium.launch({ channel: process.env.PW_CHANNEL ?? "msedge" });
const page = await browser.newPage();
for (const [svg, size, name] of [
  ["icon.svg", 192, "icon-192.png"],
  ["icon.svg", 512, "icon-512.png"],
  ["maskable.svg", 512, "maskable-512.png"],
]) {
  await page.setViewportSize({ width: size, height: size });
  const data = readFileSync(path.join(icons, svg), "utf8");
  await page.setContent(`<html><body style="margin:0;background:transparent">${data.replace("<svg ", `<svg style="display:block;width:${size}px;height:${size}px" `)}</body></html>`);
  writeFileSync(path.join(icons, name), await page.screenshot({ omitBackground: true, clip: { x: 0, y: 0, width: size, height: size } }));
  console.log(`wrote ${name}`);
}
await browser.close();

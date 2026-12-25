#!/usr/bin/env node
// App store graphics for the Android app, in the layout of apps/mobile/fastlane/metadata/android
// (read by fastlane supply for Google Play, and by F-Droid):
//
//   * images/featureGraphic.png  1024 x 500, English and Romanian, drawn from the project's logo
//   * images/icon.png            512 x 512, the app's icon (apps/mobile/assets/icon.png)
//   * images/phoneScreenshots    saved by `node apps/mobile/tests/mobile.e2e.mjs --screenshots <dir>`;
//                                flattened here to RGB, as Google Play takes no alpha channel
//
//   node scripts/store-graphics.mjs      (Playwright's browser: PW_CHANNEL, default msedge)
import { copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright";
import sharp from "sharp";

const root = path.join(path.dirname(fileURLToPath(import.meta.url)), "..");
const metadata = path.join(root, "apps", "mobile", "fastlane", "metadata", "android");
const logo = readFileSync(path.join(root, "docs", "assets", "logo.svg"), "utf8").replace(/<title>.*?<\/title>/, "");

const TEXT = {
  "en-US": { tagline: "Read today. Preserve for tomorrow.", line: "Read, check and keep books offline", lang: "en" },
  ro: { tagline: "Citește azi. Păstrează pentru mâine.", line: "Citește, verifică și păstrează cărți offline", lang: "ro" },
};

const page = (t) => `<!doctype html>
<html lang="${t.lang}"><head><meta charset="utf-8"><style>
  html, body { margin: 0; }
  body { width: 1024px; height: 500px; overflow: hidden; display: flex; align-items: center; gap: 56px; padding: 0 72px; box-sizing: border-box;
    background: radial-gradient(circle at 18% 30%, #16797a 0%, #0b5a5b 45%, #073f40 100%); color: #f8f4ec;
    font-family: "Iowan Old Style", "Palatino Linotype", Palatino, "Book Antiqua", Georgia, serif; }
  .logo { flex: none; width: 220px; height: 220px; filter: drop-shadow(0 14px 28px rgba(0, 0, 0, 0.35)); }
  .logo svg { width: 100%; height: 100%; }
  h1 { margin: 0; font-size: 84px; line-height: 1; font-weight: 700; letter-spacing: -0.01em; }
  .tagline { margin: 18px 0 0; font-size: 34px; font-style: italic; color: #e9b25a; }
  .line { margin: 26px 0 0; padding-top: 22px; border-top: 2px solid rgba(248, 244, 236, 0.28); font-size: 25px; color: rgba(248, 244, 236, 0.88);
    font-family: "Segoe UI", system-ui, sans-serif; }
</style></head><body>
  <div class="logo">${logo}</div>
  <div><h1>4Eve Library</h1><p class="tagline">${t.tagline}</p><p class="line">${t.line}</p></div>
</body></html>`;

const browser = await chromium.launch({ channel: process.env.PW_CHANNEL ?? "msedge" });
try {
  const tab = await browser.newPage({ viewport: { width: 1024, height: 500 }, deviceScaleFactor: 1 });
  for (const [locale, t] of Object.entries(TEXT)) {
    const images = path.join(metadata, locale, "images");
    mkdirSync(images, { recursive: true });
    await tab.setContent(page(t), { waitUntil: "load" });
    const spill = await tab.evaluate(() => {
      const box = document.querySelector("div:last-child").getBoundingClientRect();
      return { right: box.right, bottom: box.bottom, width: document.documentElement.scrollWidth, height: document.documentElement.scrollHeight };
    });
    if (spill.width > 1024 || spill.height > 500 || spill.right > 1024 - 24 || spill.bottom > 500 - 24) throw new Error(`${locale}: the text does not fit the graphic (${JSON.stringify(spill)})`);
    const png = await tab.screenshot({ type: "png" });
    await sharp(png).removeAlpha().png().toFile(path.join(images, "featureGraphic.png"));
    copyFileSync(path.join(root, "apps", "mobile", "assets", "icon.png"), path.join(images, "icon.png"));
    const shots = path.join(images, "phoneScreenshots");
    for (const file of existsSync(shots) ? readdirSync(shots).filter((f) => f.endsWith(".png")) : []) {
      const full = path.join(shots, file);
      const data = readFileSync(full);
      if ((await sharp(data).metadata()).hasAlpha) await sharp(data).removeAlpha().png({ compressionLevel: 9 }).toFile(full);
    }
    console.log(`${locale}: feature graphic, icon${existsSync(shots) ? `, ${readdirSync(shots).length} screenshots` : ""}`);
  }
} finally {
  await browser.close();
}

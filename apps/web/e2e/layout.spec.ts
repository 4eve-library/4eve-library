import { mkdirSync } from "node:fs";
import path from "node:path";
import { expect, test } from "@playwright/test";
import { base, editionIds, EN } from "./helpers";

// Viewport matrix from the brief (360, 390, 768, 1280, 1920 CSS px and an ultrawide display).
const WIDTHS = [360, 390, 768, 1280, 1920, 3440];
const SHOTS = path.join("test-results", "screens");

for (const width of WIDTHS) {
  test(`no horizontal overflow or clipped controls at ${width}px`, async ({ page, request }) => {
    test.setTimeout(90_000);
    mkdirSync(SHOTS, { recursive: true });
    const lighthouse = (await editionIds(request, "The Lighthouse Keeper's Almanac"))[0]!;
    await page.setViewportSize({ width, height: width < 800 ? 800 : 1000 });
    await page.addInitScript(() => sessionStorage.setItem("4eve.search.pending", JSON.stringify({ query: "lighthouse" })));
    const pages: [string, string][] = [
      ["home", "/en/"],
      ["search", "/en/search/"],
      ["edition", `/en/edition/?c=demo&id=${lighthouse}`],
      ["reader", `/en/read/?c=demo&id=${lighthouse}`],
      ["library", "/en/library/"],
      ["catalogs", "/en/catalogs/"],
      ["home-ro", "/ro/"],
    ];
    const problems: string[] = [];
    for (const [name, url] of pages) {
      await page.goto(`${base()}${url}`);
      await expect(page.locator("main")).not.toBeEmpty();
      await expect(page.getByRole("status").filter({ hasText: EN["state.loading"]! })).toHaveCount(0);
      await page.waitForLoadState("networkidle");
      const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
      if (overflow > 1) problems.push(`${name}: page overflows by ${overflow}px`);
      // Buttons and links must not be clipped by their containers.
      const clipped = await page.evaluate(() =>
        Array.from(document.querySelectorAll<HTMLElement>("main button, main a, header button, header a"))
          .filter((el) => el.offsetParent !== null && el.scrollWidth > el.clientWidth + 2 && getComputedStyle(el).overflow !== "visible")
          .map((el) => el.textContent?.trim().slice(0, 40)),
      );
      if (clipped.length) problems.push(`${name}: clipped ${clipped.join(", ")}`);
      await page.screenshot({ path: path.join(SHOTS, `${width}-${name}.png`), fullPage: width <= 1280 });
    }
    expect(problems).toEqual([]);
  });
}

test("pseudo-locale: long strings fit and every message key is translated", async ({ page }) => {
  const keys = Object.keys(EN);
  for (const width of [360, 1280]) {
    await page.setViewportSize({ width, height: 900 });
    for (const url of ["/en-XA/", "/en-XA/library/", "/en-XA/settings/", "/en-XA/about/", "/en-XA/preserve/", "/en-XA/catalogs/"]) {
      await page.goto(`${base()}${url}`);
      await expect(page.locator("main")).not.toBeEmpty();
      const text = await page.locator("body").innerText();
      expect(text).toContain("⟦");
      expect(keys.filter((k) => text.includes(k))).toEqual([]);
      const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
      expect(overflow, `${url} at ${width}px`).toBeLessThanOrEqual(1);
    }
  }
});

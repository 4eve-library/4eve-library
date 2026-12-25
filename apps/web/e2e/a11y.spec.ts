import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";
import { base, editionId, editionIds, EN } from "./helpers";

const TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];
const COMBOS: [string, string][] = [
  ["en", "light"],
  ["ro", "dark"],
  ["en", "sepia"],
  ["ro", "contrast"],
];

async function pages(request: import("@playwright/test").APIRequestContext) {
  const lighthouse = (await editionIds(request, "The Lighthouse Keeper's Almanac"))[0]!;
  const restricted = await editionId(request, "The Lighthouse Keeper's Almanac (large print, reading-room copy)");
  const scan = await editionId(request, "Register of the Old Mill, 1887");
  return [
    ["home", "/"],
    ["search", "/search/"],
    ["ask", "/ask/"],
    ["connections", "/connections/"],
    ["edition", `/edition/?c=demo&id=${lighthouse}`],
    ["restricted edition", `/edition/?c=demo&id=${restricted}`],
    ["reader", `/read/?c=demo&id=${lighthouse}`],
    ["scan review", `/read/?c=demo&id=${scan}`],
    ["library", "/library/"],
    ["settings", "/settings/"],
    ["preserve", "/preserve/"],
    ["catalogs", "/catalogs/"],
    ["about", "/about/"],
  ] as const;
}

async function settle(page: Page) {
  await expect(page.locator("main")).not.toBeEmpty();
  await expect(page.getByRole("status").filter({ hasText: EN["state.loading"]! })).toHaveCount(0);
  await page.waitForTimeout(150);
}

for (const [locale, theme] of COMBOS) {
  test(`axe WCAG 2.2 AA: every page in ${locale} with the ${theme} theme`, async ({ page, request }) => {
    test.setTimeout(120_000);
    await page.addInitScript(([t]) => {
      localStorage.setItem("4eve.theme", t!);
      sessionStorage.setItem("4eve.search.pending", JSON.stringify({ query: "lighthouse" }));
    }, [theme]);
    const report: string[] = [];
    for (const [name, path] of await pages(request)) {
      await page.goto(`${base()}/${locale}${path}`);
      await settle(page);
      await expect(page.locator("html")).toHaveAttribute("data-theme", theme);
      const result = await new AxeBuilder({ page }).withTags(TAGS).analyze();
      for (const v of result.violations) report.push(`${name}: ${v.id} (${v.impact}) ${v.nodes.map((n) => n.target.join(" ")).slice(0, 3).join(" | ")}`);
    }
    expect(report).toEqual([]);
  });
}

test("axe WCAG 2.2 AA: reader panels and dialogs while open", async ({ page, request }) => {
  const lighthouse = (await editionIds(request, "The Lighthouse Keeper's Almanac"))[0]!;
  const report: string[] = [];
  const check = async (name: string) => {
    const result = await new AxeBuilder({ page }).withTags(TAGS).analyze();
    for (const v of result.violations) report.push(`${name}: ${v.id} (${v.impact}) ${v.nodes.map((n) => n.target.join(" ")).slice(0, 3).join(" | ")}`);
  };
  await page.goto(`${base()}/en/read/?c=demo&id=${lighthouse}`);
  await settle(page);
  for (const panel of ["reader.contents", "reader.find", "reader.notes", "reader.settings"] as const) {
    const button = page.getByRole("button", { name: EN[panel]!, exact: true });
    if ((await button.count()) === 0) continue;
    await button.click();
    await expect(page.locator("#reader-panel")).toBeVisible();
    await check(`reader ${panel}`);
    await button.click();
  }
  await page.goto(`${base()}/en/edition/?c=demo&id=${lighthouse}`);
  await settle(page);
  for (const action of ["action.cite", "action.report", "action.addToShelf"] as const) {
    await page.getByRole("button", { name: EN[action]!, exact: true }).click();
    await expect(page.getByRole("dialog")).toBeVisible();
    await check(`dialog ${action}`);
    await page.getByRole("dialog").getByRole("button", { name: EN["action.close"]! }).click();
  }
  expect(report).toEqual([]);
});

test("keyboard: skip link first, focus visible, search reachable with '/' and results with arrow keys", async ({ page }) => {
  await page.goto(`${base()}/en/`);
  await page.keyboard.press("Tab");
  const skip = page.getByRole("link", { name: EN["nav.skip"]! });
  await expect(skip).toBeFocused();
  const outline = await skip.evaluate((el) => getComputedStyle(el).outlineWidth);
  expect(parseFloat(outline)).toBeGreaterThanOrEqual(2);
  await page.keyboard.press("Enter");
  await expect(page.locator("main")).toBeFocused();

  await page.goto(`${base()}/en/search/`);
  await expect(page.locator("main h1")).toBeVisible();
  await page.locator("body").press("/");
  await expect(page.getByRole("searchbox")).toBeFocused();
  await page.keyboard.type("lighthouse");
  await page.keyboard.press("Enter");
  const results = page.locator("a[data-result]");
  await expect(results.first()).toBeVisible();
  await results.first().focus();
  await page.keyboard.press("ArrowDown");
  await expect(results.nth(1)).toBeFocused();
});

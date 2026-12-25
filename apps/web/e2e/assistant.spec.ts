import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";
import { base } from "./helpers";

// The research assistant in a real browser: verbatim quotations with their sources, the reader
// opened at the quotation, an honest abstention, and the same in Romanian.
test("the research assistant quotes permitted passages, opens them in context and abstains otherwise", async ({ page }) => {
  await page.goto(`${base()}/en/ask/`);
  await expect(page.getByRole("heading", { level: 1, name: "Ask the library" })).toBeVisible();
  await expect(page.getByRole("navigation", { name: "Main navigation" }).getByRole("link", { name: "Ask", exact: true })).toBeVisible();

  const question = page.getByLabel("Your question");
  await question.fill("When is the lamp cleaned?");
  await page.getByRole("button", { name: "Ask", exact: true }).click();
  const quote = page.locator("blockquote").first();
  await expect(quote).toContainText("The lamp is cleaned at four.");
  await expect(quote).toHaveAttribute("lang", "en");
  await expect(page.getByText("The same sentence appears in:")).toBeVisible();
  await page.getByText("Exact location for citing").first().click();
  await expect(page.locator("code").first()).toContainText(/^4eve:col_[a-z2-7]{26}\/edn_[a-z2-7]{26}@2#passage=\d+&chars=\d+-\d+$/);
  const scan = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"]).analyze();
  expect(scan.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(", ")}`), "an answer on screen meets WCAG 2.2 AA").toEqual([]);

  await page.getByRole("link", { name: "Read in context" }).first().click();
  await expect(page).toHaveURL(/\/en\/read\/\?/);
  expect(page.url(), "the quotation never travels in the URL").not.toContain("lamp");
  await expect(page.getByRole("searchbox")).toHaveValue("The lamp is cleaned at four.");
  await expect(page.getByText("1 match")).toBeVisible();

  // Letters from the Delta may be read, but its rights do not allow machine processing.
  await page.goto(`${base()}/en/ask/`);
  await page.getByLabel("Your question").fill("How often does the ferry run?");
  await page.keyboard.press("Enter");
  await expect(page.getByText("The passages found do not answer this question well enough to quote.", { exact: false })).toBeVisible();
  await expect(page.locator("blockquote")).toHaveCount(0);

  await page.goto(`${base()}/ro/ask/`);
  await expect(page.getByRole("heading", { level: 1, name: "Întreabă biblioteca" })).toBeVisible();
  await page.getByLabel("Întrebarea dumneavoastră").fill("Cine cobora primul la Târgu Jiu?");
  await page.getByRole("button", { name: "Întreabă", exact: true }).click();
  const romanian = page.locator("blockquote").first();
  await expect(romanian).toContainText("bunicul cobora întotdeauna primul");
  await expect(romanian).toHaveAttribute("lang", "ro");
});

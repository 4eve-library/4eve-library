import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";
import { startNode } from "./global-setup";
import { base, editionId, EN, RO, watchErrors } from "./helpers";

const TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];
// One demo author is spelled with a comma below (U+0219) on this edition and with a cedilla
// (U+015F) on its work. The graph links the two spellings as a lead for reviewers, not as a fact.
const TITLE = "\u0162es\u0103toarea din \u015eiria";
const COMMA = "Elena Mure\u0219an (demo author)";
const CEDILLA = "Elena Mure\u015fan (demo author)";

const fill = (message: string, values: Record<string, string | number>) => message.replace(/\{(\w+)\}/g, (_, key: string) => String(values[key]));
const plural = (messages: Record<string, string>, key: string, count: number) => fill((messages[key] as unknown as Record<string, string>)[count === 1 ? "one" : "other"]!, { count });

async function axe(page: Page, where: string) {
  const scan = await new AxeBuilder({ page }).withTags(TAGS).analyze();
  expect(scan.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(", ")}`), `${where} meets WCAG 2.2 AA`).toEqual([]);
}

test("connections of an edition: declared links, an inferred link between two spellings, and the way back", async ({ page, request }) => {
  const errors = watchErrors(page);
  const id = await editionId(request, TITLE);
  await page.goto(`${base()}/en/edition/?c=demo&id=${id}`);
  const section = page.getByRole("region", { name: EN["graph.title"]! });
  const start = section.getByRole("heading", { level: 3, name: fill(EN["graph.of"]!, { label: TITLE }) });
  await expect(start).toBeVisible();
  await expect(start, "the first load never moves focus").not.toBeFocused();
  await expect(section.getByText(EN["graph.edge.edition-of.out"]!, { exact: true })).toBeVisible();
  await expect(section.getByRole("link", { name: TITLE, exact: true })).toHaveAttribute("href", /^\/en\/work\/\?c=demo&id=wrk_[a-z2-7]{26}$/);
  await expect(section.getByText(`${EN["graph.edge.contributor.out"]} (${EN["role.author"]})`, { exact: true })).toBeVisible();
  await expect(section.getByText(EN["graph.basis.declared"]!, { exact: true })).toHaveCount(3);
  await expect(section.getByRole("button", { name: EN["graph.back"]!, exact: true }), "nothing to go back to yet").toHaveCount(0);

  await section.getByRole("button", { name: fill(EN["graph.exploreNamed"]!, { label: COMMA }), exact: true }).click();
  const author = section.getByRole("heading", { level: 3, name: fill(EN["graph.of"]!, { label: COMMA }) });
  await expect(author).toBeFocused();
  await expect(section.getByText(`${EN["graph.edge.contributor.in"]} (${EN["role.author"]})`, { exact: true })).toBeVisible();
  await expect(section.getByRole("link", { name: TITLE, exact: true })).toHaveAttribute("href", `/en/edition/?c=demo&id=${id}`);
  await expect(section.getByText(EN["graph.edge.same-name.out"]!, { exact: true })).toBeVisible();
  const inferred = `${fill(EN["graph.basis.inferred"]!, { method: "folded-name/1", confidence: 70 })} · ${EN["graph.review.unreviewed"]}`;
  await expect(section.getByText(inferred, { exact: true })).toBeVisible();
  await axe(page, "an inferred link on the edition page");

  await section.getByRole("button", { name: fill(EN["graph.exploreNamed"]!, { label: CEDILLA }), exact: true }).click();
  await expect(section.getByRole("heading", { level: 3, name: fill(EN["graph.of"]!, { label: CEDILLA }) })).toBeFocused();
  await expect(section.getByRole("link", { name: TITLE, exact: true }), "the other spelling is the work's").toHaveAttribute("href", /^\/en\/work\//);

  await section.getByRole("button", { name: EN["graph.back"]!, exact: true }).click();
  await expect(author).toBeFocused();
  await section.getByRole("button", { name: EN["graph.back"]!, exact: true }).click();
  await expect(start).toBeFocused();
  await expect(section.getByRole("button", { name: EN["graph.back"]!, exact: true })).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("the Connections page starts from the most connected names, in English and in Romanian", async ({ page }) => {
  const errors = watchErrors(page);
  await page.goto(`${base()}/en/connections/`);
  await expect(page.getByRole("heading", { level: 1, name: EN["graph.title"]! })).toBeVisible();
  await expect(page.getByRole("navigation", { name: EN["nav.primary"]! }).getByRole("link", { name: EN["nav.connections"]!, exact: true })).toHaveAttribute("aria-current", "page");
  await expect(page.getByRole("heading", { level: 2, name: EN["graph.start"]! })).toBeVisible();
  // The most connected first: the press that published three editions.
  const press = page.getByRole("main").getByRole("button").first();
  await expect(press).toHaveAccessibleName(`Harbour Light Press (fictional) (${EN["graph.kind.institution"]}, ${plural(EN, "graph.hubEdges", 3)})`);
  await press.click();
  await expect(page.getByRole("heading", { level: 2, name: fill(EN["graph.of"]!, { label: "Harbour Light Press (fictional)" }) })).toBeFocused();
  await expect(page.getByText(EN["graph.edge.publisher.in"]!, { exact: true })).toHaveCount(3);
  await expect(page.getByRole("main").getByRole("link", { name: /^The Lighthouse Keeper's Almanac/ })).toHaveCount(3);
  await page.getByRole("button", { name: EN["graph.back"]!, exact: true }).click();
  await expect(page.getByRole("heading", { level: 2, name: EN["graph.start"]! })).toBeFocused();

  await page.goto(`${base()}/ro/connections/`);
  await expect(page.getByRole("heading", { level: 1, name: RO["graph.title"]! })).toBeVisible();
  await expect(page.getByRole("navigation", { name: RO["nav.primary"]! }).getByRole("link", { name: RO["nav.connections"]!, exact: true })).toBeVisible();
  await page.getByRole("button", { name: new RegExp(`^${COMMA.replace(/[()]/g, "\\$&")} `) }).click();
  await expect(page.getByRole("heading", { level: 2, name: fill(RO["graph.of"]!, { label: COMMA }) })).toBeFocused();
  await expect(page.getByText(RO["graph.edge.same-name.out"]!, { exact: true })).toBeVisible();
  await expect(page.getByText(`${fill(RO["graph.basis.inferred"]!, { method: "folded-name/1", confidence: 70 })} · ${RO["graph.review.unreviewed"]}`, { exact: true })).toBeVisible();
  await axe(page, "a neighborhood in Romanian");
  expect(errors).toEqual([]);
});

test("a node that does not offer the graph shows no connections anywhere", async ({ page, request }) => {
  const node = await startNode(process.env.E2E_LIBRARY!);
  try {
    const api = `${node.url}/api/v1/catalogs/demo`;
    const refused = await request.get(`${api}/graph`);
    expect(refused.status()).toBe(501);
    expect((await refused.json()).code).toBe("FEATURE_UNAVAILABLE");
    expect((await (await request.get(api)).json()).graph).toBe(false);

    await page.goto(`${node.url}/en/connections/`);
    await expect(page.getByText(EN["graph.unavailable"]!)).toBeVisible();
    await expect(page.getByRole("navigation", { name: EN["nav.primary"]! }).getByRole("link", { name: EN["nav.connections"]!, exact: true })).toHaveCount(0);
    const id = await editionId(request, TITLE);
    await page.goto(`${node.url}/en/edition/?c=demo&id=${id}`);
    await expect(page.getByRole("heading", { level: 1, name: TITLE })).toBeVisible();
    await expect(page.getByRole("region", { name: EN["graph.title"]! })).toHaveCount(0);
  } finally {
    await node.stop();
  }
});

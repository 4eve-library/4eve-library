import { expect, test } from "@playwright/test";
import { createValidator } from "../../../packages/contracts/src/index.mjs";
import { base, edition, editionId, editionIds, EN, RO, watchErrors } from "./helpers";

test.describe("A01 language", () => {
  test.use({ locale: "ro-RO" });

  test("fresh install under a Romanian locale opens in English; a Romanian choice persists; book language is unchanged", async ({ page }) => {
    const errors = watchErrors(page);
    expect(await page.evaluate(() => navigator.language)).toBe("ro-RO");
    await page.goto(`${base()}/`);
    await expect(page).toHaveURL(`${base()}/en/`);
    await expect(page.locator("html")).toHaveAttribute("lang", "en");
    await expect(page.getByRole("heading", { level: 1 })).toHaveText("Find something to read");

    await page.getByRole("group", { name: "Language" }).getByRole("link", { name: "Română" }).click();
    await expect(page).toHaveURL(`${base()}/ro/`);
    await expect(page.locator("html")).toHaveAttribute("lang", "ro");
    await expect(page.getByRole("heading", { level: 1 })).toHaveText("Găsește ceva de citit");

    await page.goto(`${base()}/`);
    await expect(page).toHaveURL(`${base()}/ro/`);

    await page.getByRole("searchbox").first().fill("lighthouse");
    await page.getByRole("button", { name: "Caută" }).first().click();
    await expect(page.getByRole("heading", { name: /ediții?/ }).first()).toBeVisible();
    await expect(page.getByRole("link", { name: "The Lighthouse Keeper's Almanac", exact: true }).first()).toBeVisible();
    await expect(page.locator("a[data-result]", { hasText: "Almanahul paznicului de far" })).toHaveAttribute("lang", "ro");
    expect(errors).toEqual([]);
  });

  test("an explicit localized URL takes priority over the saved choice", async ({ page }) => {
    await page.goto(`${base()}/en/`);
    await page.evaluate(() => localStorage.setItem("4eve.locale", "ro"));
    await page.goto(`${base()}/en/about/`);
    await expect(page.locator("html")).toHaveAttribute("lang", "en");
    await expect(page.getByRole("heading", { level: 1 })).toHaveText("About 4Eve Library");
  });
});

test("search keeps terms out of the URL, explains matches and corrects typos", async ({ page, context }) => {
  const errors = watchErrors(page);
  await page.goto(`${base()}/en/`);
  await page.getByRole("searchbox").fill("Targu Jiu");
  await page.getByRole("button", { name: "Search", exact: true }).click();
  await expect(page).toHaveURL(`${base()}/en/search/`);
  await expect(page.locator("a[data-result]", { hasText: "Drumul spre Târgu Jiu" })).toBeVisible();
  await expect(page.getByText(EN["search.note.accents"]!, { exact: false }).first()).toBeVisible();
  expect(page.url()).not.toContain("Targu");

  await page.getByRole("searchbox").fill("lighthuose");
  await page.getByRole("button", { name: "Search", exact: true }).click();
  await expect(page.getByText(EN["search.corrected"]!.replace("{query}", "lighthuose").replace("{corrected}", "lighthouse"))).toBeVisible();

  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  await page.getByRole("button", { name: EN["search.share"]! }).click();
  const link = await page.evaluate(() => navigator.clipboard.readText());
  expect(link).toContain("/en/search/?q=lighthuose");
  await page.goto(link);
  await expect(page.getByText(EN["search.corrected"]!.replace("{query}", "lighthuose").replace("{corrected}", "lighthouse"))).toBeVisible();
  expect(errors).toEqual([]);
});

test("A03 duplicate bytes under different rights: separate provenance and action-level permissions", async ({ page, request }) => {
  const restricted = await editionId(request, "The Lighthouse Keeper's Almanac (large print, reading-room copy)");
  const r = await edition(request, restricted);
  // The open first edition holds exactly the same bytes under different rights.
  const candidates = await Promise.all((await editionIds(request, "The Lighthouse Keeper's Almanac")).map((id) => edition(request, id)));
  const a = candidates.find((c) => c.artifacts[0]?.sha256 === r.artifacts[0]!.sha256);
  expect(a, "an open edition shares the restricted copy's bytes").toBeDefined();
  expect(a!.artifacts[0]!.actions.read!.allowed).toBe(true);
  expect(r.artifacts[0]!.actions.read).toMatchObject({ allowed: false, reason_code: "RIGHTS_AUDIENCE" });
  const raw = await request.get(`${base()}/api/v1/catalogs/demo/objects/sha256/${r.artifacts[0]!.sha256}?artifact=${r.artifacts[0]!.id}`);
  expect(raw.status()).toBe(403);
  const allowed = await request.get(`${base()}/api/v1/catalogs/demo/objects/sha256/${a!.artifacts[0]!.sha256}?artifact=${a!.artifacts[0]!.id}`);
  expect(allowed.status()).toBe(200);

  await page.goto(`${base()}/en/edition/?c=demo&id=${restricted}`);
  await expect(page.getByRole("button", { name: "Read" })).toHaveAttribute("aria-disabled", "true");
  await expect(page.getByText(EN["reason.RIGHTS_AUDIENCE"]!).first()).toBeVisible();
  await page.goto(`${base()}/en/read/?c=demo&id=${restricted}`);
  await expect(page.getByText(EN["reader.notAllowed"]!.replace("{reason}", EN["reason.RIGHTS_AUDIENCE"]!))).toBeVisible();
});

test("metadata-only listings, holds and withdrawals are explained or absent", async ({ page, request }) => {
  const atlas = await editionId(request, "Atlas of Unbuilt Bridges");
  await page.goto(`${base()}/en/edition/?c=demo&id=${atlas}`);
  await expect(page.getByText(EN["availability.metadataOnly"]!).first()).toBeVisible();
  await expect(page.getByText(EN["reason.NO_FILES"]!).first()).toBeVisible();
  const search = await request.post(`${base()}/api/v1/catalogs/demo/search`, { data: { query: "withdrawn map" } });
  expect(JSON.stringify(await search.json())).not.toContain("Withdrawn Map");
  const archivist = await request.post(`${base()}/api/v1/catalogs/demo/search`, { data: { query: "archivist garden" } });
  expect(JSON.stringify(await archivist.json())).not.toContain("Archivist");
  await page.goto(`${base()}/en/edition/?c=demo&id=edn_aaaaaaaaaaaaaaaaaaaaaaaaaa`);
  await expect(page.getByText(EN["state.notFound"]!)).toBeVisible();
});

test("A02 guest journey: search, compare editions, read, cite, bookmark, highlight and save offline", async ({ page, context }) => {
  const errors = watchErrors(page);
  await page.goto(`${base()}/en/`);
  await page.getByRole("searchbox").fill("lighthouse keeper");
  await page.getByRole("button", { name: "Search", exact: true }).click();
  await page.locator("a[data-result]", { hasText: /^The Lighthouse Keeper's Almanac$/ }).first().click();
  await expect(page.getByRole("heading", { level: 1 })).toHaveText("The Lighthouse Keeper's Almanac");
  await expect(page.getByRole("heading", { name: "Other editions of this work" })).toBeVisible();
  await expect(page.getByRole("region", { name: "Other editions of this work" }).getByRole("link", { name: "Almanahul paznicului de far" })).toBeVisible();
  await expect(page.getByText(/^[0-9a-f]{64}$/).first()).toBeVisible();

  await page.getByRole("button", { name: "Cite" }).click();
  const dialog = page.getByRole("dialog", { name: "Cite this edition" });
  await dialog.getByLabel("Citation format").selectOption("bibtex");
  await expect(dialog.locator("[data-citation]")).toContainText("@book");
  await expect(dialog.locator("[data-citation]")).toContainText("Lighthouse");
  await dialog.getByRole("button", { name: "Close" }).click();

  await page.getByRole("region", { name: "Actions" }).getByRole("button", { name: "Save offline" }).click();
  await expect(page.getByRole("status").filter({ hasText: "Saved offline" })).toBeVisible();

  await page.getByRole("region", { name: "Actions" }).getByRole("link", { name: "Read", exact: true }).click();
  await expect(page.getByText(EN["reader.verified"]!, { exact: false })).toBeVisible();
  const article = page.locator("article[lang='en']");
  await expect(article).toContainText("lamp");

  // Select a phrase and highlight it; the highlight is kept locally with its anchor.
  await page.evaluate(() => {
    const p = document.querySelector("article [data-block='1']")!;
    const range = document.createRange();
    range.setStart(p.firstChild!, 0);
    range.setEnd(p.firstChild!, 10);
    const sel = window.getSelection()!;
    sel.removeAllRanges();
    sel.addRange(range);
  });
  await page.getByRole("button", { name: "Highlight selection" }).click();
  await expect(page.getByText("Highlight saved on this device.")).toBeVisible();
  await page.keyboard.press("b");
  await expect(page.getByText("Bookmark added.")).toBeVisible();
  await page.getByRole("button", { name: "Notes and highlights" }).click();
  await expect(page.locator("#reader-panel blockquote")).toHaveCount(1);

  await page.keyboard.press("/");
  await page.locator("#reader-panel input[type=search]").fill("lamp");
  await expect(page.locator("#reader-panel [role=status]")).toContainText(/match/);

  // Offline: the saved copy opens without the node.
  await context.setOffline(true);
  await page.reload();
  await expect(article).toContainText("lamp");
  await expect(page.getByText("Opened from the copy saved on this device.")).toBeVisible();
  await context.setOffline(false);

  await page.goto(`${base()}/en/library/`);
  await expect(page.getByRole("heading", { name: "Reading progress" })).toBeVisible();
  await expect(page.getByRole("link", { name: "The Lighthouse Keeper's Almanac" }).first()).toBeVisible();
  expect(errors.filter((e) => !e.includes("ERR_INTERNET_DISCONNECTED") && !e.includes("Failed to load resource"))).toEqual([]);
});

test("preserve page publishes verification age without storage details", async ({ page }) => {
  const errors = watchErrors(page);
  await page.goto(`${base()}/en/preserve/`);
  const panel = page.getByRole("region", { name: EN["preserve.custody.title"]! });
  await expect(panel).toBeVisible();
  await expect(panel.getByTestId("custody-summary")).toContainText(EN["preserve.custody.healthy"]!);
  await expect(panel.getByText(EN["preserve.custody.oldest"]!)).toBeVisible();
  const text = (await page.locator("main").innerText()).toLowerCase();
  for (const secret of ["vault", "quarantine", "node.sqlite", "keys/", "/collections/", "\\"]) expect(text, `public page leaks "${secret}"`).not.toContain(secret);
  await expect(panel.getByTestId("offline-summary")).toContainText("1 copy on removable media. Current 1, overdue 0, unknown 0, damaged 0, lost 0.");
  const risks = panel.getByRole("region", { name: EN["preserve.risks.title"]! });
  await expect(risks).toContainText(EN["preserve.risks.administrationText"]!);
  await expect(risks).not.toContainText(EN["preserve.risks.noOffline"]!);
  await expect(risks).not.toContainText("recorded as lost");
  // The demo keeps every copy at one node: one collection with a single verified copy, and one
  // whose copies (this node and its removable medium) share one administration.
  await expect(risks.getByTestId("copy-targets")).toContainText("1 collection has a single verified copy");
  await expect(risks.getByTestId("copy-targets")).toContainText("1 collection keeps every verified copy in one failure domain");
  await page.goto(`${base()}/ro/preserve/`);
  await expect(page.getByRole("region", { name: RO["preserve.custody.title"]! })).toBeVisible();
  expect(errors).toEqual([]);
});

test("catalogs page shows trust settings, keys and the published policy without paths", async ({ page }) => {
  const errors = watchErrors(page);
  await page.goto(`${base()}/en/preserve/`);
  await page.getByRole("link", { name: `${EN["preserve.catalogs"]} →` }).click();
  await expect(page.getByRole("heading", { level: 1, name: EN["catalogs.title"]! })).toBeVisible();
  const demo = page.getByRole("listitem").filter({ has: page.getByRole("heading", { name: "4Eve demo collection" }) });
  await expect(demo.getByText(EN["catalogs.source.workspace"]!)).toBeVisible();
  await expect(demo.getByText("1 curator signature (1 required).")).toBeVisible();
  const keys = demo.getByRole("table", { name: /^Trusted keys \(1\); releases need 1$/ });
  await expect(keys.getByRole("rowheader", { name: "ana-curator" })).toBeVisible();
  await expect(keys.getByRole("cell", { name: /^ed25519:[0-9a-f]{32}$/ })).toBeVisible();
  await expect(demo.getByRole("heading", { name: "Published policy (version 1)" })).toBeVisible();
  await expect(demo.getByText("Standard originals: 3 complete copies with 3 independent operators, at least 1 offline.")).toBeVisible();
  const text = (await page.locator("main").innerText()).toLowerCase();
  for (const secret of ["vault", "node.sqlite", "keys/", "/collections/", "\\", ".key"]) expect(text, `public page leaks "${secret}"`).not.toContain(secret);
  await page.goto(`${base()}/ro/catalogs/`);
  await expect(page.getByRole("heading", { level: 1, name: RO["catalogs.title"]! })).toBeVisible();
  await expect(page.getByText(RO["catalogs.source.workspace"]!).first()).toBeVisible();
  expect(errors).toEqual([]);
});

test("UX-10: readers of a followed copy see whether it is current, and why newer releases are held back", async ({ page, request }) => {
  const errors = watchErrors(page);
  const real = await (await request.get(`${base()}/api/v1/catalogs/demo/trust`)).json();
  const states = {
    following: { state: "following", since: "2026-09-01T10:00:00Z", active: 2, newest: 2, last_success: "2026-09-21T10:00:00Z" },
    needs_trust: { state: "needs_trust", since: "2026-09-21T10:00:00Z", active: 2, newest: 3, last_success: "2026-09-20T10:00:00Z" },
  };
  const contract = createValidator({ closed: true });
  for (const follow of Object.values(states)) expect(contract.validate("api:CatalogTrust", { ...real, follow })).toEqual([]);
  let follow: unknown = states.following;
  await page.route("**/api/v1/catalogs/demo/trust", (route) => route.fulfill({ json: { ...real, follow } }));
  await page.goto(`${base()}/en/catalogs/`);
  const demo = page.getByRole("listitem").filter({ has: page.getByRole("heading", { name: "4Eve demo collection" }) });
  await expect(demo.getByText(EN["catalogs.follow.following"]!.split("{date}")[0]!)).toBeVisible();
  follow = states.needs_trust;
  await page.reload();
  const held = (m: Record<string, string>) => m["catalogs.follow.needs_trust"]!.split("{since}")[1]!.replace("{active}", "2").trim();
  await expect(demo.getByText(held(EN), { exact: false })).toBeVisible();
  await page.goto(`${base()}/ro/catalogs/`);
  await expect(page.getByText(held(RO), { exact: false })).toBeVisible();
  expect(errors).toEqual([]);
});
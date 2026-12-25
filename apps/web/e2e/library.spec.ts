import { readFileSync } from "node:fs";
import { expect, test } from "@playwright/test";
import { createValidator } from "../../../packages/contracts/src/index.mjs";
import { base, editionId, EN } from "./helpers";

test("My Library: shelves, favorites and saved searches stay local; export, delete everything and import back", async ({ page, request }) => {
  const sent: string[] = [];
  page.on("request", (r) => sent.push(`${r.url()} ${r.postData() ?? ""}`));
  const id = await editionId(request, "A Grammar of Small Things");
  await page.goto(`${base()}/en/edition/?c=demo&id=${id}`);
  const actions = page.getByRole("region", { name: EN["edition.actions"]! });
  await actions.getByRole("button", { name: EN["action.favorite"]! }).click();
  await expect(actions.getByRole("button", { name: EN["action.unfavorite"]! })).toBeVisible();

  await actions.getByRole("button", { name: EN["action.addToShelf"]! }).click();
  const dialog = page.getByRole("dialog", { name: EN["action.addToShelf"]! });
  await dialog.getByLabel(EN["library.shelf.new"]!).fill("Winter reading shelf");
  await dialog.getByRole("button", { name: EN["library.shelf.create"]! }).click();
  await expect(dialog.getByRole("checkbox", { name: "Winter reading shelf" })).toBeChecked();
  await dialog.getByRole("button", { name: EN["action.close"]! }).click();

  await page.getByRole("link", { name: EN["nav.search"]!, exact: true }).click();
  await page.getByRole("searchbox").fill("bees");
  await page.getByRole("button", { name: EN["search.submit"]!, exact: true }).click();
  await page.getByRole("button", { name: EN["search.save"]! }).click();
  await expect(page.getByText(EN["search.saved"]!)).toBeVisible();

  await page.goto(`${base()}/en/library/`);
  await expect(page.getByRole("heading", { name: "Winter reading shelf" })).toBeVisible();
  await expect(page.getByRole("region", { name: EN["library.favorites"]! }).getByRole("link", { name: "A Grammar of Small Things" })).toBeVisible();
  await expect(page.getByRole("button", { name: "bees" })).toBeVisible();

  const [download] = await Promise.all([page.waitForEvent("download"), page.getByRole("button", { name: EN["library.export"]! }).click()]);
  const file = await download.path();
  const exported = JSON.parse(readFileSync(file, "utf8"));
  expect(createValidator({ closed: true }).validate("personal-export", exported), "export matches spec/v1/schemas/personal-export.schema.json").toEqual([]);
  expect(exported.schema).toBe("4eve.personal-export/1");
  expect(exported.shelves).toHaveLength(1);
  expect(exported.favorites).toHaveLength(1);
  expect(exported.searches).toHaveLength(1);

  await page.getByRole("button", { name: EN["library.deleteAll"]! }).click();
  const confirm = page.getByRole("dialog", { name: EN["library.deleteAll"]! });
  await expect(confirm.getByText(EN["library.deleteConfirm"]!)).toBeVisible();
  await confirm.getByRole("button", { name: EN["library.deleteAll"]! }).click();
  await expect(page.getByText(EN["library.deleted"]!)).toBeVisible();
  await expect(page.getByRole("heading", { name: "Winter reading shelf" })).toHaveCount(0);

  await page.locator("input[type=file]").setInputFiles(file);
  await expect(page.getByText(EN["library.imported"]!.replace("{count}", "3"))).toBeVisible();
  await expect(page.getByRole("heading", { name: "Winter reading shelf" })).toBeVisible();

  // Personal data never left the browser: no request carried the shelf name.
  expect(sent.filter((s) => s.includes("Winter reading shelf"))).toEqual([]);
});

test("UX-10: an interrupted save keeps nothing, a saved copy shows which release's permissions it carries, and a newer export is explained", async ({ page, request, context }) => {
  const id = await editionId(request, "Notes on Winter Bees");
  await page.goto(`${base()}/en/edition/?c=demo&id=${id}`);
  const actions = page.getByRole("region", { name: EN["edition.actions"]! });
  const content = "**/api/v1/catalogs/*/artifacts/*/content*";
  // The connection drops while the files arrive: the reader is told, and nothing is kept.
  await page.route(content, (route) => route.abort("connectionreset"));
  await actions.getByRole("button", { name: EN["action.saveOffline"]! }).click();
  await expect(page.getByRole("status").filter({ hasText: EN["reason.TRANSFER_INTERRUPTED"]! })).toBeVisible();
  await expect(actions.getByRole("button", { name: EN["action.saveOffline"]! })).toBeVisible();
  await page.unroute(content);
  await actions.getByRole("button", { name: EN["action.saveOffline"]! }).click();
  await expect(actions.getByRole("button", { name: EN["action.removeOffline"]! })).toBeVisible();

  // Without the library node, the edition opens from this device with the date and release of its permissions.
  const { release } = (await (await request.get(`${base()}/api/v1/catalogs/demo`)).json()) as { release: { sequence: number } };
  await context.route("**/api/v1/**", (route) => route.abort("connectionrefused"));
  await page.reload();
  const [before, after] = EN["edition.offlineSnapshot"]!.split("{date}") as [string, string];
  await expect(page.getByText(before, { exact: false })).toContainText(after.replace("{sequence}", String(release.sequence)));
  await context.unroute("**/api/v1/**");

  // Back online, the library no longer allows keeping the edition: the saved copy is removed and the reader told why.
  const expired = { allowed: false, reason_code: "RIGHTS_EXPIRED", explanation: "The permission expired." };
  await page.route(`**/api/v1/catalogs/demo/editions/${id}`, async (route) => {
    const response = await route.fetch();
    const body = await response.json();
    for (const a of body.artifacts) a.actions.save_offline = expired;
    body.actions.save_offline = expired;
    await route.fulfill({ response, json: body });
  });
  await page.reload();
  await expect(page.getByText(EN["reason.SAVE_NO_LONGER_ALLOWED"]!)).toBeVisible();
  await expect(actions.getByRole("button", { name: EN["action.removeOffline"]! })).toHaveCount(0);
  await page.unroute(`**/api/v1/catalogs/demo/editions/${id}`);
  await page.reload();
  await expect(actions.getByRole("button", { name: EN["action.saveOffline"]! })).toBeVisible();
  await expect(page.getByText(EN["reason.SAVE_NO_LONGER_ALLOWED"]!)).toHaveCount(0);

  // A file exported by a newer version of the app is explained, and nothing changes.
  await page.goto(`${base()}/en/library/`);
  await page.locator("input[type=file]").setInputFiles({ name: "newer.json", mimeType: "application/json", buffer: Buffer.from(JSON.stringify({ schema: "4eve.personal-export/2", shelves: [] })) });
  await expect(page.getByText(EN["reason.IMPORT_NEWER_SCHEMA"]!)).toBeVisible();
});

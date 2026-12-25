import { mkdtempSync, rmSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { chromium, expect, test, type Response } from "@playwright/test";
import { startNode } from "./global-setup";
import { EN } from "./helpers";

const channel = process.env.PW_CHANNEL ?? "msedge";

test("A11 cold offline start: with the node stopped, the installed app and a saved book open from this device", async () => {
  test.setTimeout(180_000);
  const node = await startNode(process.env.E2E_LIBRARY!);
  const profile = mkdtempSync(path.join(os.tmpdir(), "4eve-profile-"));
  const launch = () => chromium.launchPersistentContext(profile, { channel: channel === "chromium" ? undefined : channel, locale: "en-US" });
  try {
    let context = await launch();
    let page = context.pages()[0] ?? (await context.newPage());
    await page.goto(`${node.url}/en/`);
    await page.evaluate(async () => {
      await navigator.serviceWorker.ready;
      for (let i = 0; i < 100; i += 1) {
        const key = (await caches.keys()).find((k) => k.startsWith("4eve-shell-"));
        if (key && (await (await caches.open(key)).keys()).length > 100) return;
        await new Promise((r) => setTimeout(r, 200));
      }
      throw new Error("application shell was not cached");
    });
    const search = await page.request.post(`${node.url}/api/v1/catalogs/demo/search`, { data: { query: "", page_size: 100 } });
    const hits = ((await search.json()) as { groups: { editions: { edition_id: string; title: string }[] }[] }).groups.flatMap((g) => g.editions);
    const id = hits.find((h) => h.title === "Notes on Winter Bees")!.edition_id;
    await page.goto(`${node.url}/en/edition/?c=demo&id=${id}`);
    await page.getByRole("region", { name: EN["edition.actions"]! }).getByRole("button", { name: EN["action.saveOffline"]! }).click();
    await expect(page.getByText(EN["action.savedOffline"]!, { exact: true })).toBeVisible();
    await context.close();

    // Cold start: browser restarted, library node gone.
    await node.stop();
    context = await launch();
    page = context.pages()[0] ?? (await context.newPage());
    const network: string[] = [];
    page.on("response", (r: Response) => {
      if (!r.fromServiceWorker() && !r.url().startsWith("blob:") && !r.url().startsWith("data:")) network.push(r.url());
    });
    await page.goto(`${node.url}/en/library/`);
    await expect(page.getByRole("heading", { level: 1 })).toHaveText(EN["library.title"]!);
    await page.getByRole("region", { name: EN["library.offline"]! }).getByRole("link", { name: "Notes on Winter Bees" }).click();
    await expect(page.locator(".pdf-page .textLayer")).toContainText(/bee/i);
    await expect(page.getByText(EN["reader.fromOffline"]!).first()).toBeVisible();
    // Nothing was answered by the network: every response came from the service worker or local storage.
    expect(network).toEqual([]);
    await context.close();
  } finally {
    await node.stop();
    rmSync(profile, { recursive: true, force: true });
  }
});

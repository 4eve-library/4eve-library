import { readFileSync } from "node:fs";
import { expect, type APIRequestContext, type Page } from "@playwright/test";

/** Canonical English UI strings; tests assert the localized message for each stable code. */
export const EN = JSON.parse(readFileSync(new URL("../../../packages/i18n/messages/en.json", import.meta.url), "utf8")) as Record<string, string>;
export const RO = JSON.parse(readFileSync(new URL("../../../packages/i18n/messages/ro.json", import.meta.url), "utf8")) as Record<string, string>;

export const base = () => {
  const url = process.env.E2E_BASE_URL;
  if (!url) throw new Error("E2E_BASE_URL is not set (global setup did not run)");
  return url;
};

interface Hit {
  edition_id: string;
  title: string;
}

/** Edition ids are generated per demo run, so tests look them up by exact title. */
export async function editionIds(request: APIRequestContext, title: string, catalog = "demo"): Promise<string[]> {
  const response = await request.post(`${base()}/api/v1/catalogs/${catalog}/search`, { data: { query: "", page_size: 100, sort: "title" } });
  expect(response.ok()).toBeTruthy();
  const body = (await response.json()) as { groups: { editions: Hit[] }[] };
  const ids = body.groups.flatMap((g) => g.editions).filter((e) => e.title === title).map((e) => e.edition_id);
  if (ids.length === 0) throw new Error(`no edition titled ${title}`);
  return ids;
}

export async function editionId(request: APIRequestContext, title: string, catalog = "demo"): Promise<string> {
  const ids = await editionIds(request, title, catalog);
  if (ids.length > 1) throw new Error(`${ids.length} editions are titled ${title}; use editionIds`);
  return ids[0]!;
}

export async function edition(request: APIRequestContext, id: string, catalog = "demo") {
  const response = await request.get(`${base()}/api/v1/catalogs/${catalog}/editions/${id}`);
  expect(response.ok()).toBeTruthy();
  return response.json() as Promise<{ artifacts: { id: string; media_type: string; sha256: string; role: string; actions: Record<string, { allowed: boolean; reason_code: string }> }[] }>;
}

/** Collect console errors and CSP violations; tests assert none occurred. */
export function watchErrors(page: Page): string[] {
  const errors: string[] = [];
  page.on("console", (msg) => {
    // Playwright's own probes into the script-less EPUB sandbox are (correctly) blocked; not app errors.
    if (msg.type() === "error" && !msg.text().startsWith("Blocked script execution in 'about:srcdoc'")) errors.push(msg.text());
  });
  page.on("pageerror", (err) => errors.push(String(err)));
  return errors;
}

export async function waitForServiceWorker(page: Page) {
  await page.evaluate(async () => {
    const reg = await navigator.serviceWorker.ready;
    if (!navigator.serviceWorker.controller) await new Promise((r) => navigator.serviceWorker.addEventListener("controllerchange", r, { once: true }));
    return reg.active?.state;
  });
}

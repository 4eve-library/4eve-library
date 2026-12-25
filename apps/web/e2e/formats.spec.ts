import { createHash } from "node:crypto";
import { strToU8, zipSync } from "fflate";
import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";
import { base, edition, editionId, editionIds, EN, watchErrors } from "./helpers";

test("EPUB: sanitized chapters in a script-less sandbox, contents, chapter navigation and search", async ({ page, request }) => {
  const errors = watchErrors(page);
  const id = await editionId(request, "A Grammar of Small Things");
  await page.goto(`${base()}/en/read/?c=demo&id=${id}`);
  const frame = page.locator("iframe[sandbox]");
  await expect(frame).toHaveAttribute("sandbox", "allow-same-origin");
  await expect(frame.contentFrame().locator("h1")).toBeVisible();
  await page.getByRole("button", { name: EN["reader.contents"]! }).click();
  const toc = page.getByRole("navigation", { name: EN["reader.contents"]! });
  const entries = toc.getByRole("button");
  expect(await entries.count()).toBeGreaterThan(1);
  const second = (await entries.nth(1).textContent())!.trim();
  await entries.nth(1).click();
  await expect(frame.contentFrame().locator("h1")).toHaveText(second);
  await expect(page.getByText(EN["reader.chapter"]!.replace("{chapter}", "2").replace("{total}", String(await entries.count())))).toBeVisible();
  await page.getByRole("button", { name: EN["reader.find"]! }).click();
  await page.locator("#reader-panel input[type=search]").fill("the");
  await expect(page.locator("#reader-panel [role=status]")).toContainText(/\d/);
  expect(errors).toEqual([]);
});

test("PDF: rendered page with a selectable text layer and an honest accessibility notice", async ({ page, request }) => {
  const errors = watchErrors(page);
  const id = await editionId(request, "Notes on Winter Bees");
  await page.goto(`${base()}/en/read/?c=demo&id=${id}`);
  await expect(page.locator(".pdf-page canvas")).toBeVisible();
  await expect(page.locator(".pdf-page .textLayer")).toContainText(/bee/i);
  await expect(page.getByText(EN["reader.pdf.untagged"]!)).toBeVisible();
  const next = page.getByRole("button", { name: EN["reader.next"]!, exact: true });
  if (await next.isEnabled()) {
    await next.click();
    await expect(page.getByText(/^Page 2 of \d+$/)).toBeVisible();
  }
  expect(errors).toEqual([]);
});

test("scan: image is never presented as text; OCR, word layer, differences and corrections side by side", async ({ page, request }) => {
  const errors = watchErrors(page);
  const id = await editionId(request, "Register of the Old Mill, 1887");
  await page.goto(`${base()}/en/read/?c=demo&id=${id}`);
  await expect(page.getByRole("img", { name: /Scanned page 1 of Register of the Old Mill, 1887/ })).toBeVisible();
  await expect(page.getByText(EN["reader.scanNotice"]!)).toBeVisible();
  await expect(page.getByRole("heading", { name: new RegExp(`^${EN["reader.scan.ocr"]}`) })).toBeVisible();
  // The demo's own correction is the current text; the checked transcription it replaced is history.
  await expect(page.getByRole("heading", { name: "Corrected transcription 1" })).toBeVisible();
  const current = page.getByTestId("current-text");
  await expect(current.locator("del").filter({ hasText: "REG1STER" })).toBeVisible();
  await expect(current.locator("ins").filter({ hasText: "REGISTER" })).toBeVisible();
  await expect(current).not.toContainText("Manual transcription checked");
  await expect(page.getByRole("status").filter({ hasText: /changes from the machine OCR/ })).toBeVisible();
  await page.getByRole("checkbox", { name: EN["reader.diff.toggle"]! }).uncheck();
  await expect(current.locator("del")).toHaveCount(0);
  // Word positions from the OCR layer, and the words the engine was unsure of.
  const words = page.getByRole("button", { name: EN["reader.scan.showWords"]! });
  await words.click();
  await expect(words).toHaveAttribute("aria-pressed", "true");
  await expect(page.getByTestId("ocr-words").locator("span")).toHaveCount(19);
  const uncertain = page.getByRole("heading", { name: /Words below 60% confidence/ });
  await expect(uncertain).toBeVisible();
  await expect(page.getByRole("listitem").filter({ hasText: /^Mlll · confidence \d+%$/ })).toBeVisible();
  // Every version stays readable as history.
  await page.getByText(/Files made from this scan, with their corrections \(4\)/).click();
  const history = page.locator("details ol > li");
  await expect(history).toHaveCount(4);
  await expect(history.filter({ hasText: "Checked transcription" })).toContainText(EN["reader.history.superseded"]!);
  await expect(history.filter({ hasText: "Corrected transcription 1" })).toContainText(EN["reader.history.current"]!);
  await expect(history.filter({ hasText: "Corrected transcription 1" })).toContainText("checked by radu-reviewer");
  const axe = async () => (await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"]).analyze()).violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(", ")}`);
  expect(await axe(), "the review view meets WCAG 2.2 AA").toEqual([]);
  await history.filter({ hasText: "Checked transcription" }).getByRole("link", { name: EN["reader.history.read"]! }).click();
  await expect(page.getByText(EN["reader.superseded"]!)).toBeVisible();
  expect(await axe(), "a replaced text says so accessibly").toEqual([]);
  await page.getByRole("link", { name: EN["reader.superseded.current"]! }).click();
  await expect(page.getByText(EN["reader.superseded"]!)).toHaveCount(0);
  expect(errors).toEqual([]);
});

test("research: an original and its translation compared paragraph by paragraph", async ({ page, request }) => {
  const ro = await editionId(request, "Almanahul paznicului de far");
  const en = await editionIds(request, "The Lighthouse Keeper's Almanac");
  await page.goto(`${base()}/en/compare/?c=demo&a=${en[0]}&b=${ro}`);
  await expect(page.getByRole("heading", { level: 1 })).toHaveText(EN["compare.title"]!);
  await expect(page.locator("ol li div[lang='ro']").first()).not.toBeEmpty();
  await expect(page.locator("ol li div[lang='en']").first()).not.toBeEmpty();
});

const HOSTILE_CHAPTER = `<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" xml:lang="en">
<head><title>x</title><link rel="stylesheet" href="https://evil.example/s.css"/><script>parent.pwned = 1</script></head>
<body>
<h1>Hostile chapter</h1>
<script>parent.pwned = 2; top.pwned = 2;</script>
<img src="https://evil.example/track.png" alt="tracker image"/>
<img src="missing.png" onerror="parent.pwned = 3"/>
<p onclick="parent.pwned = 4" id="clicky">Safe paragraph text</p>
<p><a id="jslink" href="javascript:parent.pwned=5">script link</a></p>
<iframe src="https://evil.example/frame"></iframe>
<form action="https://evil.example/f"><input name="q"/><button>send</button></form>
<p style="background:url(https://evil.example/bg.png)">styled</p>
<svg xmlns="http://www.w3.org/2000/svg"><script>parent.pwned = 6</script><image href="https://evil.example/i.png"/></svg>
<object data="https://evil.example/o.swf"></object>
</body></html>`;

function hostileEpub(): Uint8Array {
  const files: Record<string, Uint8Array> = {
    mimetype: strToU8("application/epub+zip"),
    "META-INF/container.xml": strToU8(`<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>`),
    "OEBPS/content.opf": strToU8(`<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Hostile</dc:title><dc:language>en</dc:language></metadata><manifest><item id="c1" href="c1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="c1"/></spine></package>`),
    "OEBPS/c1.xhtml": strToU8(HOSTILE_CHAPTER),
  };
  return zipSync(files);
}

test("A10 hostile EPUB: no script runs, no remote request is made, nothing escapes the frame", async ({ page, request }) => {
  const id = await editionId(request, "A Grammar of Small Things");
  const real = await edition(request, id);
  const artifact = real.artifacts.find((a) => a.media_type === "application/epub+zip")!;
  const bytes = Buffer.from(hostileEpub());
  const sha = createHash("sha256").update(bytes).digest("hex");
  const remote: string[] = [];
  page.on("request", (r) => {
    if (!r.url().startsWith(base()) && !r.url().startsWith("blob:") && !r.url().startsWith("data:") && !r.url().startsWith("about:")) remote.push(r.url());
  });
  await page.route(`**/api/v1/catalogs/demo/editions/${id}`, async (route) => {
    const response = await route.fetch();
    const json = await response.json();
    for (const a of json.artifacts) if (a.id === artifact.id) Object.assign(a, { sha256: sha, bytes: bytes.length });
    await route.fulfill({ response, json });
  });
  await page.route(`**/api/v1/catalogs/demo/artifacts/${artifact.id}/content*`, (route) => route.fulfill({ status: 200, contentType: "application/epub+zip", body: bytes }));
  await page.goto(`${base()}/en/read/?c=demo&id=${id}&a=${artifact.id}`);
  const frame = page.frameLocator("iframe[sandbox]");
  await expect(frame.locator("h1")).toHaveText("Hostile chapter");
  await expect(frame.locator("#clicky")).toHaveText("Safe paragraph text");
  await expect(frame.getByText("[tracker image]")).toBeVisible();
  await frame.locator("#clicky").click();
  await frame.locator("#jslink").click();
  await page.waitForTimeout(500);
  const state = await page.evaluate(() => {
    const doc = document.querySelector<HTMLIFrameElement>("iframe[sandbox]")!.contentDocument!;
    return {
      pwned: (window as unknown as { pwned?: unknown }).pwned ?? null,
      scripts: doc.querySelectorAll("script, iframe, object, embed, form, input, svg, link").length,
      handlers: Array.from(doc.querySelectorAll("*")).filter((el) => Array.from(el.attributes).some((a) => a.name.startsWith("on"))).length,
      remoteRefs: doc.documentElement.outerHTML.includes("evil.example"),
    };
  });
  expect(state).toEqual({ pwned: null, scripts: 0, handlers: 0, remoteRefs: false });
  expect(remote).toEqual([]);
});

test("tampered bytes are refused before display", async ({ page, request }) => {
  const ids = await editionIds(request, "The Lighthouse Keeper's Almanac");
  const real = await edition(request, ids[0]!);
  const artifact = real.artifacts[0]!;
  await page.route(`**/api/v1/catalogs/demo/artifacts/${artifact.id}/content*`, async (route) => {
    const response = await route.fetch();
    const body = Buffer.from(await response.body());
    body[10] = body[10]! ^ 0x01;
    await route.fulfill({ response, body });
  });
  await page.goto(`${base()}/en/read/?c=demo&id=${ids[0]}&a=${artifact.id}`);
  await expect(page.getByText(EN["reader.verifyFailed"]!)).toBeVisible();
  await expect(page.locator("article[lang]")).toHaveCount(0);
});

import AxeBuilder from "@axe-core/playwright";
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { expect, test, type Page } from "@playwright/test";
import { createValidator } from "../../../packages/contracts/src/index.mjs";
import { REPO, binary, startNode, type RunningNode } from "./global-setup";
import { EN, RO, base, watchErrors } from "./helpers";

// The curator workspace acts on a workspace, so it gets its own demo library and node, started
// with --admin and a confirmation window of 0: every critical action asks for its own code. It
// also shares its bundle view, so that another operator's node can mirror it (J-ACK).
const TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];
const contract = createValidator({ closed: true });
let work = "";
let library = "";
let node: RunningNode;

test.describe.configure({ mode: "serial" });

test.beforeAll(async () => {
  test.setTimeout(180_000);
  work = mkdtempSync(path.join(os.tmpdir(), "4eve-curate-"));
  execFileSync(binary(), ["--json", "demo", "--workdir", path.join(work, "demo")], { stdio: "pipe" });
  library = path.join(work, "demo", "library");
  node = await startNode(library, {}, ["--admin", "--admin-confirm-window", "0", "--share"]);
});

test.afterAll(async () => {
  await node?.stop();
  rmSync(work, { recursive: true, force: true });
});

/** A one-time code, issued on this machine exactly as a curator would. */
function code(identity: string): string {
  return JSON.parse(execFileSync(binary(), ["--json", "admin", "code", "--as", identity, "--root", library], { encoding: "utf8" })).code as string;
}

async function signIn(page: Page, identity: string, locale = "en") {
  const m = locale === "ro" ? RO : EN;
  await page.goto(`${node.url}/${locale}/curate/`);
  await page.getByLabel(m["curate.code"]!).fill(code(identity));
  await page.getByRole("button", { name: m["curate.signIn.submit"]! }).click();
  await expect(page.getByText(m["curate.signedInAs"]!.replace("{identity}", identity))).toBeVisible();
}

async function signOut(page: Page) {
  await page.getByRole("button", { name: EN["curate.signOut"]! }).click();
  await expect(page.getByText(EN["curate.signedOut"]!)).toBeVisible();
}

async function section(page: Page, key: string) {
  await page.getByRole("navigation", { name: EN["curate.sections"]! }).getByRole("link", { name: EN[key]! }).click();
}

/** The closed contract schema of an admin answer, by method and route. */
function schemaFor(method: string, route: string): string | null {
  const p = route.replace(/^\/api\/v1\/admin/, "");
  const rules: [RegExp, RegExp, string][] = [
    [/^(GET|POST)$/, /^\/session$/, "Session"],
    [/^DELETE$/, /^\/session$/, "SignedOut"],
    [/^GET$/, /^\/overview$/, "Overview"],
    [/^GET$/, /^\/collections\/[^/]+\/items$/, "ReviewItems"],
    [/^POST$/, /^\/collections\/[^/]+\/imports$/, "ImportSummary"],
    [/^POST$/, /^\/items\/[^/]+\/decision$/, "DecisionRecord"],
    [/^GET$/, /^\/collections\/[^/]+\/release-preview$/, "ReleasePreview"],
    [/^POST$/, /^\/collections\/[^/]+\/releases$/, "ReleaseOutcome"],
    [/^GET$/, /^\/proposals$/, "Proposals"],
    [/^GET$/, /^\/collections\/[^/]+\/cases$/, "Cases"],
    [/^GET$/, /^\/custody$/, "Custody"],
    [/^GET$/, /^\/collections\/[^/]+\/repair-plan$/, "RepairReport"],
    [/^GET$/, /^\/placement$/, "Placement"],
    [/^POST$/, /^\/placement\/check$/, "Placement"],
    [/^GET$/, /^\/events$/, "Events"],
    [/^(GET|PUT)$/, /^\/collections\/[^/]+\/policy$/, "Policy"],
    [/^DELETE$/, /^\/collections\/[^/]+\/policy\/draft$/, "Policy"],
    [/^PUT$/, /^\/collections\/[^/]+\/reviewers$/, "Policy"],
    [/^GET$/, /^\/items\/[^/]+\/comparison$/, "Comparison"],
    [/^POST$/, /^\/items\/[^/]+\/(group|ungroup)$/, "Grouping"],
    [/^GET$/, /^\/collections\/[^/]+\/custodians$/, "Custodians"],
    [/^POST$/, /^\/collections\/[^/]+\/handoff$/, "HandoffOutcome"],
    [/^POST$/, /^\/collections\/[^/]+\/exports$/, "RestoreReport"],
    [/^GET$/, /^\/media$/, "MediaList"],
    [/^POST$/, /^\/media\/[^/]+\/verify$/, "MediaCheck"],
    [/^POST$/, /^\/restore\/trust$/, "TrustSummary"],
    [/^POST$/, /^\/restore\/audit$/, "AuditSummary"],
    [/^POST$/, /^\/restore$/, "RestoreReport"],
    [/^POST$/, /^\/collections\/[^/]+\/trust-exports$/, "TrustExport"],
  ];
  return rules.find(([m, r]) => m.test(method) && r.test(p))?.[2] ?? null;
}

/** Every successful admin answer the page receives, to validate against the closed contract. */
function captureAdmin(page: Page): [string, string, unknown][] {
  const seen: [string, string, unknown][] = [];
  page.on("response", async (r) => {
    const url = new URL(r.url());
    if (url.pathname.startsWith("/api/v1/admin/") && r.ok()) seen.push([r.request().method(), url.pathname, await r.json().catch(() => null)]);
  });
  return seen;
}

function validateAdmin(seen: [string, string, unknown][], expected: string[]) {
  const checked = new Set<string>();
  for (const [method, route, body] of seen) {
    const name = schemaFor(method, route);
    expect(name, `${method} ${route} has a contract`).not.toBeNull();
    if (name && body !== null) {
      expect(contract.validate(`admin:${name}`, body), `${method} ${route}`).toEqual([]);
      checked.add(name);
    }
  }
  for (const name of expected) expect(checked.has(name), `a ${name} answer was validated`).toBe(true);
}

async function axe(page: Page, name: string, report: string[]) {
  await expect(page.getByRole("status").filter({ hasText: EN["state.loading"]! })).toHaveCount(0);
  const result = await new AxeBuilder({ page }).withTags(TAGS).analyze();
  for (const v of result.violations) report.push(`${name}: ${v.id} (${v.impact}) ${v.nodes.map((n) => n.target.join(" ")).slice(0, 3).join(" | ")}`);
}

test("J-CURATE: reviewers and curators work through the web with one-time codes; a confirmed release is served at once", async ({ page, request }) => {
  test.setTimeout(180_000);
  const errors = watchErrors(page);
  const report: string[] = [];
  const responses = captureAdmin(page);

  // Signing in needs a code from this machine; a wrong code is explained, not just refused.
  await page.goto(`${node.url}/en/curate/`);
  await expect(page.getByRole("heading", { name: EN["curate.signIn.title"]! })).toBeVisible();
  await axe(page, "sign-in", report);
  await page.getByLabel(EN["curate.code"]!).fill("AAAA-BBBB-CCCC-DDDD");
  await page.getByRole("button", { name: EN["curate.signIn.submit"]! }).click();
  await expect(page.locator("main").getByRole("alert")).toHaveText(EN["reason.ADMIN_CODE_INVALID"]!);

  // A rights reviewer sees the held item and the storage rules apply unchanged.
  await signIn(page, "radu-reviewer");
  await expect(page.getByRole("table", { name: EN["curate.overview.caption"]! })).toBeVisible();
  await axe(page, "overview", report);
  await section(page, "curate.view.review");
  const held = page.getByRole("button", { name: new RegExp(`^${EN["curate.decision.approve"]}: `) }).first();
  await expect(held).toBeVisible();
  await axe(page, "review queue", report);
  await held.click();
  const decision = page.getByRole("dialog");
  await decision.getByLabel(EN["curate.decision.reason"]!).fill("Checked the statement");
  await axe(page, "decision dialog", report);
  await decision.getByRole("button", { name: EN["curate.decision.approve"]!, exact: true }).click();
  await expect(decision.getByRole("alert")).toContainText(EN["reason.RIGHTS_REVIEW_REQUIRED"]!);
  await decision.getByRole("button", { name: EN["action.cancel"]! }).click();
  await signOut(page);

  // The curator stages a folder on this computer; staging never publishes.
  await signIn(page, "ana-curator");
  await section(page, "curate.view.review");
  await page.getByLabel(EN["curate.import.path"]!).fill(path.join(REPO, "fixtures", "recovery"));
  await page.getByRole("button", { name: EN["curate.import.submit"]!, exact: true }).click();
  await expect(page.getByText("Staged 3 items for review.")).toBeVisible();
  await signOut(page);

  // The reviewer approves each staged item with a recorded reason.
  await signIn(page, "radu-reviewer");
  await section(page, "curate.view.review");
  for (const title of ["Lamp", "River", "Shelf"]) {
    await page.getByRole("button", { name: `${EN["curate.decision.approve"]}: ${title}`, exact: true }).click();
    const dialog = page.getByRole("dialog");
    await dialog.getByLabel(EN["curate.decision.reason"]!).fill("Test-only permission confirmed");
    await dialog.getByRole("button", { name: EN["curate.decision.approve"]!, exact: true }).click();
    await expect(page.getByText(`Recorded: ${title} is now Approved.`)).toBeVisible();
  }
  await signOut(page);

  // The curator previews the release, sees the consequences and confirms with a fresh code.
  await signIn(page, "ana-curator");
  await section(page, "curate.view.release");
  const added = page.getByRole("table", { name: "Listed for the first time (3)" });
  await expect(added).toBeVisible();
  for (const title of ["Lamp", "River", "Shelf"]) await expect(added.getByRole("rowheader", { name: title })).toBeVisible();
  await expect(page.getByText(EN["curate.release.outcome.publish"]!.replace("{sequence}", "3"))).toBeVisible();
  await axe(page, "release preview", report);
  const sign = EN["curate.release.sign"]!.replace("{sequence}", "3");
  await page.getByRole("button", { name: sign }).click();
  const confirm = page.getByRole("dialog", { name: sign });
  await expect(confirm.getByText(EN["curate.release.consequence.signed"]!.replace("{sequence}", "3"))).toBeVisible();
  await expect(confirm.getByText("4eve admin code --as ana-curator")).toBeVisible();
  await axe(page, "release confirmation", report);
  await confirm.getByLabel(EN["curate.code"]!).fill(code("radu-reviewer"));
  await confirm.getByRole("button", { name: sign }).click();
  await expect(confirm.getByRole("alert")).toContainText(EN["reason.ADMIN_CODE_INVALID"]!);
  await confirm.getByLabel(EN["curate.code"]!).fill(code("ana-curator"));
  await confirm.getByRole("button", { name: sign }).click();
  await expect(page.getByText(/^Published release 3 \(checksum [0-9a-f]{64}\)\.$/)).toBeVisible();

  // Readers of this node see release 3 at once.
  const catalog = await (await request.get(`${node.url}/api/v1/catalogs/demo`)).json();
  expect(catalog.release.sequence).toBe(3);
  await page.goto(`${node.url}/en/search/`);
  await page.getByRole("searchbox").fill("River");
  await page.getByRole("searchbox").press("Enter");
  await expect(page.locator("a[data-result]").filter({ hasText: "River" }).first()).toBeVisible();

  // The audit log shows every request made through the workspace with its session.
  await page.goto(`${node.url}/en/curate/?view=audit`);
  const log = page.getByRole("table", { name: /events, newest first$/ });
  await expect(log).toBeVisible();
  for (const route of ["release.create", "review.decision", "import.stage"]) await expect(log.getByText(`"route":"${route}"`).first()).toBeVisible();
  await axe(page, "audit log", report);
  await section(page, "curate.view.custody");
  await expect(page.getByText(/copies checked; every copy matches its checksum\.$/)).toBeVisible();
  await section(page, "curate.view.proposals");
  await expect(page.getByText(EN["curate.proposals.empty"]!)).toBeVisible();
  await section(page, "curate.view.cases");
  await expect(page.getByText(EN["curate.cases.empty"]!)).toBeVisible();
  await axe(page, "empty cases", report);

  validateAdmin(responses, ["Session", "Overview", "ReviewItems", "ImportSummary", "DecisionRecord", "ReleasePreview", "ReleaseOutcome", "Events", "Custody", "Proposals", "Cases"]);
  expect(report).toEqual([]);
  expect(errors.filter((e) => !/status of 40[13]/.test(e))).toEqual([]);
});

test("curator workspace in Romanian at 360 px: translated, keyboard reachable, no overflow", async ({ page }) => {
  const report: string[] = [];
  await page.setViewportSize({ width: 360, height: 800 });
  await page.addInitScript(() => localStorage.setItem("4eve.theme", "dark"));
  await signIn(page, "ana-curator", "ro");
  await expect(page.getByRole("heading", { level: 1, name: RO["curate.title"]! })).toBeVisible();
  for (const key of ["curate.view.overview", "curate.view.review", "curate.view.release", "curate.view.cases", "curate.view.policy", "curate.view.keys", "curate.view.custody", "curate.view.placement", "curate.view.export", "curate.view.restore", "curate.view.audit"]) {
    await page.getByRole("navigation", { name: RO["curate.sections"]! }).getByRole("link", { name: RO[key]! }).click();
    await expect(page.getByRole("status").filter({ hasText: RO["state.loading"]! })).toHaveCount(0);
    const overflow = await page.evaluate(() => {
      const width = document.documentElement.clientWidth;
      const wide = [...document.querySelectorAll("main *")]
        .filter((el) => el.getBoundingClientRect().right > width + 1 && !el.closest("[role=region]"))
        .map((el) => `${el.tagName.toLowerCase()}.${(el.getAttribute("class") ?? "").split(" ").slice(0, 3).join(".")} "${(el.textContent ?? "").slice(0, 40)}"`);
      return { by: document.documentElement.scrollWidth - width, wide: wide.slice(0, 5) };
    });
    expect(overflow.by, `${key} overflows: ${overflow.wide.join(" | ")}`).toBeLessThanOrEqual(1);
    await axe(page, `ro ${key}`, report);
  }
  // Tables scroll inside a focusable region instead of widening the page.
  const region = page.locator('div[role="region"][tabindex="0"]').first();
  await region.focus();
  await expect(region).toBeFocused();
  expect(report).toEqual([]);
});

test("the curator workspace explains how to enable it on a node started without --admin", async ({ page }) => {
  await page.goto(`${base()}/en/curate/`);
  await expect(page.getByText(EN["curate.disabled.title"]!)).toBeVisible();
  await expect(page.getByText("4eve serve --admin --root <workspace>")).toBeVisible();
  await page.goto(`${base()}/ro/curate/`);
  await expect(page.getByText(RO["curate.disabled.title"]!)).toBeVisible();
});

test("J-STEWARD: policy drafts, side-by-side comparison, key handoff and verified export through the web", async ({ page, request }) => {
  test.setTimeout(180_000);
  const errors = watchErrors(page);
  const report: string[] = [];
  const responses = captureAdmin(page);
  execFileSync(binary(), ["--json", "identity", "create", "bea", "--role", "curator", "--root", library], { stdio: "pipe" });
  const sequence = async () => (await (await request.get(`${node.url}/api/v1/catalogs/demo`)).json()).release.sequence as number;

  // Policy: a draft changes nothing until the release that publishes it.
  await signIn(page, "ana-curator");
  await section(page, "curate.view.policy");
  await expect(page.getByRole("heading", { name: "Policy: 4Eve demo collection" })).toBeVisible();
  await expect(page.getByText(/^Version 1 is in effect/)).toBeVisible();
  await axe(page, "policy", report);
  await page.getByLabel(EN["curate.policy.separation"]!).uncheck();
  await page.getByLabel(EN["curate.setting.preservation.class"]!).selectOption("priority");
  await page.getByRole("button", { name: EN["curate.policy.usePilot"]! }).click();
  await page.getByRole("button", { name: EN["curate.policy.save"]! }).click();
  await expect(page.getByText("Saved draft 2. It takes effect when the next release publishes it.")).toBeVisible();
  const draft = page.getByRole("table", { name: /^Changes in the draft/ });
  await expect(draft.getByRole("rowheader", { name: "Separation of duties" })).toBeVisible();
  await expect(draft.getByRole("row", { name: /^Complete copies 3 5$/ })).toBeVisible();
  await axe(page, "policy draft", report);
  await section(page, "curate.view.release");
  await expect(page.getByRole("table", { name: /^Policy changes/ }).getByRole("rowheader", { name: "Preservation class" })).toBeVisible();
  const next = (await sequence()) + 1;
  const sign = EN["curate.release.sign"]!.replace("{sequence}", String(next));
  await page.getByRole("button", { name: sign }).click();
  const confirm = page.getByRole("dialog", { name: sign });
  await confirm.getByLabel(EN["curate.code"]!).fill(code("ana-curator"));
  await confirm.getByRole("button", { name: sign }).click();
  await expect(page.getByText(new RegExp(`^Published release ${next} `))).toBeVisible();
  await section(page, "curate.view.policy");
  await expect(page.getByText(`Version 2 is in effect, published in release ${next}.`, { exact: false })).toBeVisible();

  // Comparison: a second source describes River with the same bytes under its own work.
  const second = path.join(work, "second-source");
  mkdirSync(second, { recursive: true });
  copyFileSync(path.join(REPO, "fixtures", "recovery", "river.txt"), path.join(second, "river.txt"));
  writeFileSync(
    path.join(second, "4eve-import.json"),
    JSON.stringify({
      schema: "4eve.import/1",
      source: { name: "Second test source", terms: "Test-only permission for the purposes test and demo; not a public license.", provenance: "Written for the curator workspace test." },
      works: [{ key: "river-b", titles: [{ value: "River", lang: "en" }], contributors: [{ name: "A second cataloguer", role: "author" }], original_language: "en" }],
      editions: [
        {
          key: "river-b-en",
          work: "river-b",
          title: "River",
          language: "en",
          date: { value: "2025", precision: "year" },
          publisher: "Second test source",
          files: [{ path: "river.txt", media_type: "text/plain; charset=utf-8", role: "original", label: "river.txt", text_access: "text" }],
          rights: { basis: "test-only", statement: "Test-only permission; not a public license.", license: "LicenseRef-4eve-test-only", attribution: "Second test source", grants: [{ actions: ["hold", "display_metadata"], audience: "public", territories: ["*"] }] },
        },
      ],
    }),
  );
  await section(page, "curate.view.review");
  await page.getByLabel(EN["curate.import.path"]!).fill(second);
  await page.getByRole("button", { name: EN["curate.import.submit"]!, exact: true }).click();
  await expect(page.getByText("Staged 1 item for review.")).toBeVisible();
  await page.getByRole("button", { name: `${EN["curate.compare"]}: River` }).click();
  const compare = page.getByRole("dialog", { name: "Compare descriptions: River" });
  await expect(compare.getByRole("table", { name: "Field by field" }).getByRole("rowheader", { name: /^Publisher/ })).toContainText("differs");
  await expect(compare.getByText("Same bytes", { exact: true })).toBeVisible();
  await axe(page, "comparison dialog", report);
  await compare.getByRole("button", { name: "Group under the work of match 1" }).click();
  await expect(compare.getByText("Same work", { exact: true })).toBeVisible();
  await expect(page.getByText(/^River is now listed under the same work as River/)).toBeAttached();
  await compare.getByRole("button", { name: EN["curate.compare.ungroup"]! }).click();
  await expect(compare.getByText("Same work", { exact: true })).toHaveCount(0);
  await compare.getByRole("button", { name: EN["action.close"]! }).click();

  // Keys: rotating by handoff is confirmed with a fresh code and served at once.
  await section(page, "curate.view.keys");
  await expect(page.getByRole("table", { name: "Custodians (1)" })).toBeVisible();
  await axe(page, "keys", report);
  await page.getByRole("button", { name: EN["curate.keys.handoff"]! }).click();
  const handoff = page.getByRole("dialog", { name: "Hand off 4Eve demo collection" });
  await handoff.getByLabel(EN["curate.keys.handoff.to"]!).selectOption("bea");
  await handoff.getByLabel(EN["curate.code"]!).fill(code("ana-curator"));
  await axe(page, "handoff dialog", report);
  await handoff.getByRole("button", { name: EN["curate.keys.handoff"]! }).click();
  await expect(page.getByText(new RegExp(`^Handed over to bea: release ${next + 1} is signed by both keys\\.$`))).toBeVisible();
  await expect(page.getByText(EN["curate.notStaff"]!)).toBeVisible();
  expect(await sequence()).toBe(next + 1);

  // Export: a verified copy and the trusted reference, written to folders on this machine.
  await section(page, "curate.view.export");
  await axe(page, "export", report);
  // Exports, media checks and restores write or read a whole release: slower than a click on a busy machine.
  const io = { timeout: 60_000 };
  const copy = path.join(work, "media", "demo-copy");
  const trustDir = path.join(work, "independent-channel");
  const forms = page.getByLabel(EN["curate.export.path"]!);
  await page.getByLabel(EN["curate.export.label"]!).fill("USB stick A");
  await forms.nth(0).fill(copy);
  await page.getByRole("button", { name: EN["curate.export.submit"]! }).click();
  await page.getByRole("dialog", { name: EN["curate.export.copy"]! }).getByRole("button", { name: EN["curate.export.submit"]! }).click();
  await expect(page.getByText(new RegExp(`^Exported release ${next + 1}: `))).toBeVisible(io);
  await forms.nth(1).fill(trustDir);
  await page.getByRole("button", { name: EN["curate.export.trustSubmit"]! }).click();
  const fingerprint = page.getByText(/^[0-9a-f]{64}$/);
  await expect(fingerprint).toBeVisible();
  const fp = (await fingerprint.textContent())!;
  const verified = JSON.parse(execFileSync(binary(), ["--json", "verify", copy, "--trust", path.join(trustDir, "trust.json")], { encoding: "utf8" }));
  expect(verified.outcome).toBe("valid");
  await axe(page, "export done", report);

  // Offline copies: the export is registered under its label and read again on demand.
  await section(page, "curate.view.custody");
  const media = page.getByRole("table", { name: /^Offline copies/ });
  await expect(media.getByRole("rowheader", { name: /^USB stick A/ })).toBeVisible();
  await axe(page, "custody with offline copies", report);
  await media.getByRole("button", { name: "Verify: USB stick A" }).click();
  await page.getByRole("dialog", { name: "Verify USB stick A" }).getByRole("button", { name: EN["curate.media.verify"]! }).click();
  await expect(page.getByText(/^USB stick A: every file matches \(\d+ objects read\)\.$/)).toBeVisible(io);

  // The restore wizard: the reference and its fingerprint, a full read of the copy, a verified restore.
  await section(page, "curate.view.restore");
  await page.getByLabel(EN["curate.restore.trustPath"]!).fill(trustDir);
  await page.getByRole("button", { name: EN["curate.restore.read"]! }).click();
  await expect(page.getByText(fp, { exact: true })).toBeVisible();
  await page.getByLabel(EN["curate.restore.compared"]!).check();
  await page.getByLabel(EN["curate.restore.sourcePath"]!).fill(copy);
  await page.getByRole("button", { name: EN["curate.restore.audit"]! }).click();
  await expect(page.getByRole("table", { name: "Copies read (1)" }).getByRole("cell", { name: EN["preserve.outcome.valid"]! })).toBeVisible(io);
  await axe(page, "restore wizard", report);
  await page.getByLabel(EN["curate.export.path"]!).fill(path.join(work, "restored"));
  await page.getByRole("button", { name: EN["curate.restore.submit"]! }).click();
  await page.getByRole("dialog", { name: EN["curate.restore.submit"]! }).getByRole("button", { name: EN["curate.restore.submit"]! }).click();
  await expect(page.getByText(/^Restored and verified: \d+ objects, /)).toBeVisible(io);
  await axe(page, "restore done", report);

  validateAdmin(responses, ["Policy", "ReleasePreview", "ReleaseOutcome", "ImportSummary", "Comparison", "Grouping", "Custodians", "HandoffOutcome", "RestoreReport", "TrustExport", "MediaList", "MediaCheck", "TrustSummary", "AuditSummary"]);
  expect(report).toEqual([]);
  expect(errors.filter((e) => !/status of 40[13]/.test(e))).toEqual([]);
});

test("J-ACK: a partner node's signed inventory acknowledges a case notification; the case file shows every step", async ({ page, request }) => {
  test.setTimeout(180_000);
  const errors = watchErrors(page);
  const report: string[] = [];
  const responses = captureAdmin(page);
  const run = (root: string, args: string[]) => JSON.parse(execFileSync(binary(), ["--json", ...args, "--root", root], { encoding: "utf8" }));
  const served = async (url: string) => {
    const list = (await (await request.get(`${url}/api/v1/catalogs`)).json()) as { catalogs: { slug: string; release: { sequence: number } }[] };
    return list.catalogs.find((c) => c.slug === "demo")?.release.sequence ?? 0;
  };

  // B, run by another operator, mirrors demo from this node and shares its copy; A pins B's card.
  const trust = path.join(work, "reference-demo");
  run(library, ["trust", "export", "--collection", "demo", "--output", trust]);
  const siteB = path.join(work, "site-b");
  run(siteB, ["init", "--demo"]);
  run(siteB, ["identity", "create", "op", "--role", "operator"]);
  const followed = run(siteB, ["follow", "add", "--trust", trust, "--source", `${node.url}/bundle/v1/demo`, "--name", "demo", "--as", "op", "--sync"]);
  expect(followed.sync[0].report.outcome).toBe("updated");
  const nodeB = await startNode(siteB, {}, ["--share"]);
  try {
    const partner = run(siteB, ["node", "init", "--operator", "Archive B", "--url", `${nodeB.url}/bundle/v1`, "--as", "op"]).card.node_id as string;
    const card = path.join(work, "card-b.json");
    run(siteB, ["node", "card", "--output", card]);
    run(library, ["identity", "create", "op-a", "--role", "operator"]);
    run(library, ["peer", "add", card, "--as", "op-a"]);

    // A rights complaint about Lamp is upheld; B and a partner without a node are notified.
    const hits = (await (await request.post(`${node.url}/api/v1/catalogs/demo/search`, { data: { query: "", page_size: 100, sort: "title" } })).json()) as {
      groups: { editions: { edition_id: string; title: string }[] }[];
    };
    const lamp = hits.groups.flatMap((g) => g.editions).find((e) => e.title === "Lamp")!.edition_id;
    const opened = run(library, ["case", "open", "--collection", "demo", "--target", lamp, "--kind", "rights", "--summary", "The rights holder withdrew permission.", "--as", "bea"]).case_id as string;
    run(library, ["case", "decide", opened, "--outcome", "upheld", "--action", "withdraw", "--reason", "The permission was withdrawn.", "--as", "radu-reviewer"]);
    run(library, ["case", "notify", opened, "--partner", partner, "--channel", "partners list", "--as", "bea"]);
    run(library, ["case", "notify", opened, "--partner", "regional-network", "--channel", "the network's mailing list", "--as", "bea"]);
    run(library, ["case", "ack", opened, "--partner", "regional-network", "--as", "bea"]);
    const next = (await served(node.url)) + 1;
    run(library, ["release", "create", "--collection", "demo", "--as", "bea"]);
    await expect.poll(() => served(node.url), { timeout: 30_000 }).toBe(next);

    // Decided cases are listed apart from those awaiting a decision; B has not acknowledged yet.
    await signIn(page, "bea");
    await section(page, "curate.view.cases");
    await expect(page.getByText(EN["curate.cases.empty"]!)).toBeVisible();
    const caseFile = async () => {
      await page.getByLabel(EN["curate.cases.filter"]!, { exact: true }).selectOption("decided");
      await page.getByRole("button", { name: `${EN["curate.case.show"]}: ${opened}` }).click();
      return page.locator(".card", { has: page.getByRole("heading", { name: EN["curate.case.title"]!.replace("{id}", opened) }) });
    };
    const waiting = EN["curate.case.pendingAcks"]!.replace("{partners}", partner);
    let file = await caseFile();
    await expect(file.getByText(waiting)).toBeVisible();
    await expect(file.getByRole("listitem")).toHaveCount(6);
    await axe(page, "case file awaiting an acknowledgment", report);

    // B's signed inventory acknowledges the notification only once B holds that release.
    expect(run(library, ["placement", "check"]).peers[0].acknowledged).toBeUndefined();
    const synced = run(siteB, ["follow", "sync", "demo"]);
    expect(synced.results[0].report.outcome).toBe("updated");
    await expect.poll(() => served(nodeB.url), { timeout: 30_000 }).toBe(next);
    expect(run(library, ["placement", "check"]).peers[0].acknowledged).toEqual([opened]);

    // The case file shows every step in words; steps no person took are marked automatic.
    await page.reload();
    file = await caseFile();
    const steps = file.getByRole("listitem");
    const step = (key: string, vars: Record<string, string | number> = {}) =>
      steps.filter({ hasText: Object.entries(vars).reduce((s, [k, v]) => s.replace(`{${k}}`, String(v)), EN[key]!) });
    await expect(steps).toHaveCount(7);
    await expect(step("curate.case.entry.opened")).toContainText("bea");
    await expect(step("curate.case.entry.decision")).toContainText("radu-reviewer");
    await expect(step("curate.case.entry.notification", { partner })).toContainText("bea");
    await expect(step("curate.case.entry.acknowledgment", { partner: "regional-network" })).toContainText("bea");
    await expect(step("curate.case.entry.published", { sequence: next })).toContainText(EN["curate.case.automatic"]!);
    await expect(step("curate.case.entry.acknowledgmentAutomatic", { partner, sequence: next })).toContainText(EN["curate.case.automatic"]!);
    await expect(file.getByText(waiting)).toHaveCount(0);
    await axe(page, "case file", report);

    // Copies across nodes: B's copy as the CLI checked it, then read in full from the browser.
    await section(page, "curate.view.placement");
    await expect(page.getByRole("heading", { level: 2, name: EN["curate.placement.title"]! })).toBeVisible();
    await expect(page.getByText(EN["curate.placement.node.none"]!), "this node has no card of its own yet").toBeVisible();
    const pinned = (EN["curate.placement.peers.caption"] as unknown as Record<string, string>).one!.replace("{count}", "1");
    const nodeId = partner.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    await expect(page.getByRole("region", { name: pinned }).getByRole("rowheader", { name: new RegExp(`Archive B\\s*${nodeId}`) })).toBeVisible();
    const demo = page.getByRole("listitem", { name: /^\d+\. demo / });
    const copyB = demo.getByRole("row", { name: new RegExp(nodeId) });
    await expect(copyB).toContainText(EN["curate.placement.state.sampled"]!);
    await axe(page, "copies across nodes", report);
    const check = async (full: boolean) => {
      await page.getByRole("button", { name: EN["curate.placement.check"]!, exact: true }).click();
      const dialog = page.getByRole("dialog", { name: EN["curate.placement.check"]! });
      await dialog.getByLabel(EN["curate.placement.check.full"]!).setChecked(full);
      await dialog.getByRole("button", { name: EN["curate.placement.check"]!, exact: true }).click();
      await expect(dialog).toHaveCount(0);
    };
    await check(true);
    await expect(page.getByText(EN["curate.placement.checked"]!.replace("{answered}", "1").replace("{count}", "1"))).toBeVisible();
    await expect(copyB).toContainText(EN["curate.placement.state.witnessed"]!);

    // B goes away: its copy is unknown, not lost, and the next step is to reach its operator.
    await nodeB.stop();
    await check(false);
    await expect(page.getByText(EN["curate.placement.checkedUnreachable"]!.replace("{nodes}", "Archive B"), { exact: false })).toBeVisible();
    await expect(copyB).toContainText(EN["curate.placement.state.inaccessible"]!);
    const reach = EN["curate.placement.step.unreachable"]!.replace("{holder}", EN["curate.placement.peer"]!.replace("{operator}", "Archive B").replace("{node}", partner));
    await expect(demo.getByRole("listitem").filter({ hasText: reach })).toHaveCount(1);
    await axe(page, "an unreachable partner", report);
  } finally {
    await nodeB.stop();
  }

  validateAdmin(responses, ["Session", "Cases", "Placement"]);
  expect(report).toEqual([]);
  expect(errors.filter((e) => !/status of 40[13]/.test(e))).toEqual([]);
});

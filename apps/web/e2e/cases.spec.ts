import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { expect, test } from "@playwright/test";
import { createValidator } from "../../../packages/contracts/src/index.mjs";
import { binary } from "./global-setup";
import { base, editionId, EN, watchErrors } from "./helpers";

// The curator's and reviewers' side runs through the real CLI against the library this node
// serves, exactly as an operator would after receiving the reader's file.
function cli(args: string[]) {
  const out = execFileSync(binary(), ["--json", ...args, "--root", process.env.E2E_LIBRARY!], { encoding: "utf8" });
  return JSON.parse(out) as { case_id: string; state: string };
}

const contract = createValidator({ closed: true });

test("J-APPEAL: a reader reports an issue, follows the reasoned decision and requests review by a different person", async ({ page, request }) => {
  const errors = watchErrors(page);
  const id = await editionId(request, "Drumul spre Târgu Jiu");
  await page.goto(`${base()}/en/edition/?c=demo&id=${id}`);
  await page.getByRole("button", { name: EN["action.report"]! }).click();
  const dialog = page.getByRole("dialog", { name: EN["report.title"]! });
  await dialog.getByLabel(EN["report.kind.correction"]!).check();
  await dialog.getByLabel(EN["report.what"]!).fill("The place of publication should be Târgu Jiu, not Craiova.");
  await dialog.getByLabel(EN["report.contact"]!).fill("e2e-reader-contact");
  const [download] = await Promise.all([page.waitForEvent("download"), dialog.getByRole("button", { name: EN["report.save"]! }).click()]);
  const reportPath = (await download.path())!;
  await expect(dialog.getByRole("status").filter({ hasText: EN["report.saved"]! })).toBeVisible();
  const report = JSON.parse(readFileSync(reportPath, "utf8"));
  expect(report).toMatchObject({ schema: "4eve.case-report/1", request: "report", kind: "correction", edition_id: id, contact: "e2e-reader-contact" });
  await dialog.getByRole("button", { name: "Close" }).click();

  const opened = cli(["case", "open", "--collection", "demo", "--from-report", reportPath, "--as", "ana-curator"]);
  cli(["case", "decide", opened.case_id, "--outcome", "rejected", "--reason", "The title page names Craiova as the place of publication.", "--as", "radu-reviewer"]);
  const status = await request.post(`${base()}/api/v1/case-status`, { data: { token: report.token } });
  expect(status.ok()).toBeTruthy();
  const body = await status.json();
  expect(contract.validate("api:CaseStatus", body)).toEqual([]);
  expect(JSON.stringify(body)).not.toContain("e2e-reader-contact");

  await page.goto(`${base()}/en/library/`);
  const reports = page.getByRole("region", { name: EN["library.reports"]! });
  await reports.getByRole("button", { name: EN["library.reports.check"]! }).click();
  await expect(reports.getByText("The title page names Craiova as the place of publication.")).toBeVisible();
  await expect(reports.getByText(EN["case.outcome.rejected"]!, { exact: false })).toBeVisible();
  await reports.getByLabel(EN["case.grounds"]!).fill("The cover and the colophon both say Târgu Jiu.");
  const [reviewDownload] = await Promise.all([page.waitForEvent("download"), reports.getByRole("button", { name: EN["case.saveReview"]! }).click()]);
  await expect(reports.getByText(EN["case.reviewSaved"]!)).toBeVisible();
  expect(cli(["case", "appeal", "--from-report", (await reviewDownload.path())!, "--as", "ana-curator"]).state).toBe("appealed");
  await reports.getByRole("button", { name: EN["library.reports.check"]! }).click();
  await expect(reports.getByText(EN["case.state.appealed"]!, { exact: false })).toBeVisible();
  await expect(reports.getByText(EN["case.reviewRequested"]!)).toBeVisible();
  expect(await page.locator("main").innerText()).not.toContain("e2e-reader-contact");
  expect(errors).toEqual([]);
});

import { defineConfig, devices } from "@playwright/test";

// Real-browser journeys against a real 4Eve node serving a freshly generated demo library.
// The browser channel defaults to the installed Microsoft Edge; set PW_CHANNEL=chromium to use
// Playwright's bundled Chromium (after `npx playwright install chromium`).
const channel = process.env.PW_CHANNEL ?? "msedge";

export default defineConfig({
  testDir: "./e2e",
  globalSetup: "./e2e/global-setup.ts",
  timeout: 60_000,
  expect: { timeout: 10_000 },
  fullyParallel: true,
  // PW_WORKERS lowers parallelism on machines whose CPUs other work saturates.
  workers: process.env.PW_WORKERS ? Number(process.env.PW_WORKERS) : process.env.CI ? 2 : 4,
  reporter: [["list"], ["json", { outputFile: "test-results/e2e-results.json" }]],
  use: {
    ...devices["Desktop Chrome"],
    channel: channel === "chromium" ? undefined : channel,
    locale: "en-US",
    trace: "retain-on-failure",
    screenshot: "only-on-failure",
  },
});

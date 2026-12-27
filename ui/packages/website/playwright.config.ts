import { defineConfig, devices } from "@playwright/test";

const BASE_URL = process.env.BASE_URL ?? "http://127.0.0.1:5173";
const REPORTER_LINE = "line" as const;
const PLAYWRIGHT_ON_FIRST_RETRY = "on-first-retry" as const;

export default defineConfig({
  testDir: "./tests/e2e",
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 2 : 0,
  workers: process.env.CI ? 4 : undefined,
  reporter: process.env.CI
    ? [[REPORTER_LINE], ["html", { open: "never", outputFolder: "playwright-report" }]]
    : REPORTER_LINE,
  use: {
    baseURL: BASE_URL,
    extraHTTPHeaders: process.env.VERCEL_BYPASS_SECRET
      ? {
          "x-vercel-protection-bypass": process.env.VERCEL_BYPASS_SECRET,
          "x-vercel-set-bypass-cookie": "true",
        }
      : {},
    trace: PLAYWRIGHT_ON_FIRST_RETRY,
    screenshot: "only-on-failure",
    video: PLAYWRIGHT_ON_FIRST_RETRY,
  },
  projects: [
    {
      name: "chromium",
      use: { ...devices["Desktop Chrome"] },
    },
  ],
  // Start dev server automatically for local runs (not used in Vercel e2e mode)
  webServer: process.env.BASE_URL
    ? undefined
    : {
        command: "bun run dev -- --host 127.0.0.1",
        url: "http://127.0.0.1:5173",
        env: {
          ...process.env,
          VITE_POSTHOG_KEY: process.env.VITE_POSTHOG_KEY ?? "local-test",
          VITE_POSTHOG_HOST: process.env.VITE_POSTHOG_HOST ?? BASE_URL,
        },
        reuseExistingServer: false,
        timeout: 30_000,
      },
  outputDir: "playwright-results",
});

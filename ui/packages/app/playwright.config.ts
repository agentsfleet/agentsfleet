import { defineConfig, devices } from "@playwright/test";

// E2E dev server port — unique per package to avoid collisions with locally-running
// Next.js apps on :3000. Override by exporting BASE_URL.
const E2E_PORT = process.env.E2E_PORT ?? "3100";
const BASE_URL = process.env.BASE_URL ?? `http://localhost:${E2E_PORT}`;

// Playwright reporter + trace/video capture-mode literals, reused below.
const LINE_REPORTER = "line";
const ON_FIRST_RETRY = "on-first-retry";
// Continuous Integration (CI) `dry-app` sets AF_DRY_PROD_SERVER=1 to build once
// and serve compiled bundles via `next start`, eliminating lazy `next dev`
// route compilation and CPU contention across parallel Chromium workers.
const DRY_SERVER_COMMAND =
  process.env.AF_DRY_PROD_SERVER === "1"
    ? `bun run build:orbit && bun run --bun next build && bun run --bun next start --port ${E2E_PORT}`
    : `bun run dev -- --port ${E2E_PORT}`;

// Specs with viewport-sensitive layout, navigation, responsive styling, or
// accessibility checks run on both Desktop Chrome and Pixel 7 (`mobile-chromium`).
// Pure JavaScript transport, analytics, and logic-only mocks run on desktop once.
const MOBILE_DRY_SPECS: RegExp[] = [
  /\/a11y\.spec\.ts$/,
  /\/account-setup\.spec\.ts$/,
  /\/account-settings\.spec\.ts$/,
  /\/appearance-toggle\.spec\.ts$/,
  /\/auth-theme\.spec\.ts$/,
  /\/brand-colors\.spec\.ts$/,
  /\/chat-alignment\.spec\.ts$/,
  /\/fleet-pagination\.spec\.ts$/,
  /\/chat-typography\.spec\.ts$/,
  /\/conversation-state-parity\.spec\.ts$/,
  /\/creation-dialogs\.spec\.ts$/,
  /\/dashboard-smoke\.spec\.ts$/,
  /\/empty-fleet-design\.spec\.ts$/,
  /\/fleet-chat-disclosures\.spec\.ts$/,
  /\/fleet-config-summary\.spec\.ts$/,
  /\/fleet-effort\.spec\.ts$/,
  /\/fleet-conversation-(motion|performance|preview)\.spec\.ts$/,
  /\/fleet-interactions\.spec\.ts$/,
  /\/fleet-markdown\.spec\.ts$/,
  /\/fleet-navigation-labels\.spec\.ts$/,
  /\/fleet-scenario-acceptance\.spec\.ts$/,
  /\/fleet-summary-layout\.spec\.ts$/,
  /\/summary-cases\.spec\.ts$/,
  /\/fleet-summary-parity\.spec\.ts$/,
  /\/fleet-task-progress\.spec\.ts$/,
  /\/fleet-tool-parity\.spec\.ts$/,
  /\/human-app-(mcp|navigation)\.spec\.ts$/,
  /\/linkwarden-summary-narrow\.spec\.ts$/,
  /\/mcp-servers-apps\.spec\.ts$/,
  /\/mobile-dashboard\.spec\.ts$/,
  /\/fleet-memory\.spec\.ts$/,
  /\/new-fleet\.spec\.ts$/,
  /\/oauth-facade\.spec\.ts$/,
  /\/repo-picker-parity\.spec\.ts$/,
  /\/resource-settings\.spec\.ts$/,
  /\/smoke\.spec\.ts$/,
  /\/turn-surfaces\.spec\.ts$/,
  /\/usage-report\.spec\.ts$/,
  /\/ux-workspace-opening\.spec\.ts$/,
  /\/usage-shortcut\.spec\.ts$/,
  /\/web-research-chat\.spec\.ts$/,
];

export default defineConfig({
  testDir: "./tests/e2e",
  globalSetup: "./tests/e2e/fixtures/dry-global-setup.ts",
  // Acceptance-suite specs require Clerk DEV credentials + globalSetup
  // (see playwright.acceptance.config.ts). Exclude them from the default
  // suite so the `qa-app` lane (no Clerk env) does not collect them.
  testIgnore: ["**/acceptance/**"],
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 2 : 0,
  workers: process.env.CI ? 4 : 2,
  reporter: process.env.CI
    ? [[LINE_REPORTER], ["html", { open: "never", outputFolder: "playwright-report" }]]
    : LINE_REPORTER,
  use: {
    baseURL: BASE_URL,
    extraHTTPHeaders: process.env.VERCEL_BYPASS_SECRET
      ? {
          "x-vercel-protection-bypass": process.env.VERCEL_BYPASS_SECRET,
          "x-vercel-set-bypass-cookie": "true",
        }
      : {},
    trace: ON_FIRST_RETRY,
    screenshot: "only-on-failure",
    video: ON_FIRST_RETRY,
  },
  projects: [
    {
      name: "chromium",
      use: { ...devices["Desktop Chrome"] },
    },
    {
      name: "mobile-chromium",
      testMatch: MOBILE_DRY_SPECS,
      use: { ...devices["Pixel 7"] },
    },
  ],
  webServer: process.env.BASE_URL
    ? undefined
    : {
        command: DRY_SERVER_COMMAND,
        url: `http://localhost:${E2E_PORT}/sign-in`,
        reuseExistingServer: !process.env.CI,
        // Next.js Turbopack cold start can exceed 45s on first run after install.
        timeout: 120_000,
        // @clerk/nextjs >=7.4 hard-throws without a publishable + secret key
        // at render (no more keyless fallback), so the dry server needs both.
        // Source them from the environment — the 1Password vault in CI (see
        // .github/workflows/dry.yml) or .env.local locally — and pass them
        // through to the spawned Next server. Omit when unset so Next can
        // still load them from .env.local on disk. The publishable key is
        // public (it ships in the client bundle); the secret key never is.
        env: {
          // The dry lane declares its backend target explicitly — production
          // code (next.config.ts rewrites, lib/api/client.ts) throws on an
          // unset NEXT_PUBLIC_API_URL instead of falling back. A declared
          // api-dev here is a visible test-lane choice, not a silent default.
          NEXT_PUBLIC_API_URL: process.env.NEXT_PUBLIC_API_URL ?? "https://api-dev.agentsfleet.net",
          ...(process.env.NEXT_PUBLIC_CLERK_PUBLISHABLE_KEY
            ? { NEXT_PUBLIC_CLERK_PUBLISHABLE_KEY: process.env.NEXT_PUBLIC_CLERK_PUBLISHABLE_KEY }
            : {}),
          ...(process.env.CLERK_SECRET_KEY
            ? { CLERK_SECRET_KEY: process.env.CLERK_SECRET_KEY }
            : {}),
          NEXT_PUBLIC_CLERK_SIGN_IN_URL: "/sign-in",
          NEXT_PUBLIC_CLERK_SIGN_UP_URL: "/sign-up",
        },
      },
  outputDir: "playwright-results",
});

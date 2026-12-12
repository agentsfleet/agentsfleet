import { test, expect } from "@playwright/test";

const BASE_URL = process.env.BASE_URL ?? "http://localhost:3000";
const EXPECTED_HOSTNAME = new URL(BASE_URL).hostname;

test.describe("App smoke", () => {
  test("sign-in page loads", async ({ page }) => {
    await page.goto("/sign-in");
    await expect(page).toHaveURL(/\/sign-in/);
    await expect(page.locator("main > header").getByText("agentsfleet", { exact: true })).toBeVisible();
    const guffy = page.getByRole("img", { name: "Guffy, the agentsfleet mascot" });
    await expect(guffy).toBeVisible();
    await expect.poll(() => guffy.evaluate((img: HTMLImageElement) => img.naturalWidth)).toBeGreaterThan(0);
  });

  test("protected route stays on first-party app surfaces", async ({ page }) => {
    // `/` is the dashboard entry (redirects to `/w/<id>` when authed, `/sign-in`
    // when not). Unauthenticated here, so clerkMiddleware bounces to /sign-in.
    await page.goto("/");
    await page.waitForTimeout(MS_PER_SECOND);
    const redirected = new URL(page.url());
    expect(redirected.hostname).toBe(EXPECTED_HOSTNAME);
    expect(["/sign-in", "/"]).toContain(redirected.pathname);
    expect(page.url()).not.toContain("accounts.dev");
    await expect(page.locator("body")).toContainText(/agentsfleet|Fleets|Dashboard/);
  });
});
const MS_PER_SECOND = 1000 as const;

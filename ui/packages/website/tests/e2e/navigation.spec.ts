import { test, expect } from "@playwright/test";

/** Footer links reach current pages; removed routes show the recovery page. */

test.describe("Footer navigation", () => {
  test("handoff guide link navigates to /agents", async ({ page }) => {
    await page.goto("/");
    await page.getByRole("link", { name: "How to send work through the API" }).click();
    await expect(page).toHaveURL(/\/agents/);
    await expect(page.getByRole("heading", { level: 1 })).toContainText(
      "Connect another AI agent to your fleet",
    );
  });

  test("footer access link matches the waitlist destination", async ({ page }) => {
    await page.goto("/privacy");
    const header = page.getByTestId("header-install-cta");
    await expect(header).toHaveText("Get in touch");
    const href = await header.getAttribute("href");
    expect(href).toMatch(/\/waitlist$/);
    await expect(page.getByRole("contentinfo").getByRole("link", { name: "Get in touch", exact: true })).toHaveAttribute("href", href!);
  });

  test("footer privacy link navigates to /privacy", async ({ page }) => {
    await page.goto("/");
    await page.getByRole("contentinfo").getByRole("link", { name: /^privacy$/i }).click();
    await expect(page).toHaveURL(/\/privacy/);
    await expect(page.getByRole("heading", { level: 1 })).toContainText("Privacy Policy");
  });

  test("footer terms link navigates to /terms", async ({ page }) => {
    await page.goto("/");
    await page.getByRole("contentinfo").getByRole("link", { name: /^terms$/i }).click();
    await expect(page).toHaveURL(/\/terms/);
    await expect(page.getByRole("heading", { level: 1 })).toContainText("Terms of Service");
  });

  test("footer GitHub link opens in new tab", async ({ page }) => {
    await page.goto("/");
    const github = page.getByRole("contentinfo").getByRole("link", { name: /^Source on GitHub$/i });
    await expect(github).toHaveAttribute("target", "_blank");
    await expect(github).toHaveAttribute("rel", "noopener noreferrer");
  });
});

test("removed page URLs show not-found with working recovery links", async ({ page }) => {
  for (const path of ["/examples", "/fleets", "/pricing"]) {
    await page.goto(path);
    await expect(page).toHaveURL(path);
    await expect(page.getByRole("heading", { level: 1 })).toHaveText("This page isn’t here.");
    await page.getByRole("link", { name: "Explore agents", exact: true }).click();
    await expect(page).toHaveURL(/\/agents$/);
    await expect(page.getByRole("heading", { level: 1 })).toHaveText("Connect another AI agent to your fleet");
  }
});

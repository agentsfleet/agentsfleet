import { test, expect, type Page } from "@playwright/test";

const WAITLIST = "https://accounts.agentsfleet.net/waitlist";

type InternalLinkCase = {
  label: RegExp;
  href: string;
};

async function assertFooterLinks(page: Page) {
  const footer = page.getByRole("contentinfo");
  await expect(footer).toBeVisible();

  const dashboardHref = await page.getByTestId("header-install-cta").getAttribute("href");
  expect(dashboardHref).toMatch(/^https?:\/\//);
  await expect(footer.getByRole("link", { name: "Join waitlist", exact: true })).toHaveAttribute("href", dashboardHref!);
  await expect(footer.getByRole("link", { name: /^early access$/i })).toHaveCount(0);

  const internalFooterLinks: InternalLinkCase[] = [
    { label: /^Examples$/i, href: "/examples" },
    { label: /^Agents$/i, href: "/agents" },
    { label: /^privacy$/i, href: "/privacy" },
    { label: /^terms$/i, href: "/terms" },
    { label: /^contact$/i, href: "mailto:agentsfleet@agentmail.to" },
  ];

  for (const link of internalFooterLinks) {
    await expect(footer.getByRole("link", { name: link.label })).toHaveAttribute("href", link.href);
  }

  await expect(footer.locator('a[href^="https://docs.agentsfleet.net"]')).toHaveCount(1);
  await expect(footer.locator('a[href="https://github.com/agentsfleet/agentsfleet"]')).toHaveCount(1);
  await expect(footer.locator('a[href="https://discord.gg/H9hH2nqQjh"]')).toHaveCount(1);
}

test.describe("Cross-page link coverage", () => {
  test("Home page exposes expected internal and external links", async ({ page }) => {
    await page.goto("/");
    await expect(page.getByRole("heading", { level: 1 })).toContainText("Give an agent a job it can keep doing.");
    const nav = page.getByRole("navigation", { name: "Primary" });
    await nav.getByRole("link", { name: "Product" }).click();
    await expect(page).toHaveURL(/\/#how-it-works$/);
    await expect(page.getByRole("heading", { name: /How fleets work/ })).toBeInViewport();
    await expect(nav.getByRole("link", { name: "Docs" })).toHaveAttribute("href", "https://docs.agentsfleet.net");
    const hero = page.getByRole("region", { name: "Give an agent a job it can keep doing." });
    await expect(hero.getByRole("link", { name: "Join waitlist" })).toHaveAttribute("href", WAITLIST);
    await expect(hero.getByRole("button", { name: "Copy this task" })).toBeVisible();
    await expect(hero.getByRole("link", { name: "View pull request" })).toHaveAttribute("href", "https://github.com/agentsfleet/linkwarden/pull/5");
    await expect(page.getByTestId("header-install-cta")).toHaveAttribute("href", WAITLIST);
    await expect(page.getByTestId("pricing-cta-early-access")).toHaveAttribute("href", WAITLIST);
    const footer = page.getByRole("contentinfo");
    await footer.getByRole("link", { name: "Examples" }).click();
    await expect(page.getByRole("textbox", { name: "What should your fleet handle?" })).toBeVisible();
  });

  test("Fleets page exposes expected machine and install links", async ({ page }) => {
    await page.goto("/agents");
    await expect(page.getByRole("heading", { level: 1 })).toContainText(
      "Start a fleet from your terminal",
    );

    const nav = page.getByRole("navigation", { name: /primary/i });
    await page.getByTestId("brand-link").click();
    await expect(page).toHaveURL(/\/$/);
    await page.goto("/agents");
    await expect(page).toHaveURL(/\/agents$/);

    await nav.getByRole("link", { name: /^Product$/i }).click();
    await expect(page).toHaveURL(/\/#how-it-works$/);
    await page.goto("/agents");
    await expect(page).toHaveURL(/\/agents$/);

    await expect(nav.getByRole("link", { name: /^docs$/i })).toHaveAttribute(
      "href",
      "https://docs.agentsfleet.net",
    );

    await expect(
      page.locator('a[href="https://docs.agentsfleet.net"]').filter({ hasText: /read the docs/i }),
    ).toHaveCount(1);
    // "open dashboard" was removed from the merged install block.
    await expect(
      page.locator("a").filter({ hasText: /open dashboard/i }),
    ).toHaveCount(0);

    await expect(page.getByTestId("fleets-openapi-link")).toHaveAttribute("href", "/openapi.json");

    await assertFooterLinks(page);
  });
});

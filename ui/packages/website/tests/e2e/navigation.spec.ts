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
    await expect(header).toHaveText("Try agentsfleet");
    const href = await header.getAttribute("href");
    expect(href).toMatch(/\/waitlist$/);
    await expect(page.getByRole("contentinfo").getByRole("link", { name: "Try agentsfleet", exact: true })).toHaveAttribute("href", href!);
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

test.describe("Public routes without JavaScript", () => {
  test.use({ javaScriptEnabled: false });

  test("old examples links permanently redirect to the work section", async ({ page, request }) => {
    for (const path of ["/examples", "/examples/"]) {
      for (const method of ["GET", "HEAD"]) {
        const response = await request.fetch(path, { method, maxRedirects: 0 });
        expect(response.status()).toBe(308);
        expect(response.headers().location).toBe("/#works-with");
      }
      await page.goto(path);
      await expect(page).toHaveURL("/#works-with");
      await expect(page.locator("#works-with").getByRole("heading").first()).toBeVisible();
    }
  });

  test("missing pages and files return 404 with usable recovery links", async ({ page, request }) => {
    for (const path of ["/fleets", "/pricing", "/missing/nested/page", "/missing/file.html", "/missing/image.png"]) {
      const response = await page.goto(path);
      expect(response?.status()).toBe(404);
      await expect(page).toHaveURL(path);
      await expect(page.getByRole("heading", { level: 1 })).toHaveText("This page isn’t here.");
      await expect(page.getByRole("link", { name: "Back to home" })).toHaveAttribute("href", "/");
      await expect(page.locator('meta[name="robots"]')).toHaveAttribute("content", "noindex");
      const head = await request.head(path);
      expect(head.status()).toBe(404);
      expect((await head.body()).length).toBe(0);
    }
    await page.getByRole("link", { name: "Explore agents", exact: true }).click();
    await expect(page).toHaveURL(/\/agents$/);
    await expect(page.getByRole("heading", { level: 1 })).toHaveText("Connect another AI agent to your fleet");
  });
});

test.describe("Static footer", () => {
  test.use({ javaScriptEnabled: false });

  test("the creator, community and text guide are reachable from every public page without scripts", async ({ page }) => {
    for (const route of ["/", "/agents", "/privacy", "/terms", "/unavailable-page"]) {
      await page.goto(route);
      const footer = page.getByRole("contentinfo");
      await expect(footer.getByRole("link", { name: "Created by @indykish" })).toHaveAttribute("href", "https://github.com/indykish");
      await expect(footer.getByRole("link", { name: "Source on GitHub" })).toHaveAttribute("href", "https://github.com/agentsfleet/agentsfleet");
      await expect(footer.getByRole("link", { name: "Join agentsfleet on Discord" })).toHaveAttribute("href", "https://discord.gg/H9hH2nqQjh");
      await footer.getByRole("link", { name: "llms.txt", exact: true }).click();
      await expect(page).toHaveURL(/\/llms\.txt$/);
      await expect(page.locator("body")).toContainText("# agentsfleet");
    }
  });

  test("a keyboard opens the secondary project links", async ({ page }) => {
    await page.goto("/");
    const footer = page.getByRole("contentinfo");
    const resources = footer.getByText("Resources", { exact: true });
    await expect(footer.getByRole("link", { name: "Self-hosting guide" })).toBeHidden();
    await resources.press("Enter");
    await expect(footer.getByRole("link", { name: "Self-hosting guide" })).toBeVisible();
    await resources.press("Space");
    await expect(footer.getByRole("link", { name: "Self-hosting guide" })).toBeHidden();
  });

  test("legal pages deliver one canonical and their full text before scripts run", async ({ page }) => {
    for (const [route, title] of [["privacy", "Privacy Policy"], ["terms", "Terms of Service"]]) {
      await page.goto("/" + route);
      const main = page.getByRole("main");
      await expect(main.getByRole("heading", { level: 1 })).toHaveText(title);
      await expect(page).toHaveTitle(title + " | agentsfleet");
      await expect(page.locator('link[rel="canonical"]')).toHaveAttribute("href", "https://www.agentsfleet.net/" + route);
      await expect(main.locator("p").nth(1)).toHaveCSS("font-size", "16px");
      await expect(main.getByRole("listitem").first()).toHaveCSS("font-size", "16px");
      await expect(main.getByRole("link", { name: /agentmail/ })).toBeVisible();
      if (route === "terms") {
        await expect(main).toContainText("a fleet is an AI agent with an ongoing job in your workspace");
        await expect(main).toContainText("supported model with your own provider key");
      } else {
        await expect(main).toContainText("agentsfleet saves your message and the fleet’s reply in the conversation");
        await expect(main).toContainText("Notes it already shared stay visible to fleets with read access in the same workspace");
        await expect(main).toContainText("the runner can fetch a copy of the approved repository");
        await expect(main).toContainText("The provider serving your fleet’s model receives the prompt");
        await expect(main).toContainText("a page-reading provider may receive the requested URL");
      }
    }
  });
});

import { test, expect } from "@playwright/test";
import { LLMS_FULL_INTRO } from "../../src/lib/llms-text";

/**
 * Smoke tests — fast subset for CI pre-deploy gate.
 * Run with: bunx playwright test tests/e2e/smoke.spec.ts
 * For post-deploy Vercel: BASE_URL=https://agentsfleet.net bunx playwright test tests/e2e/smoke.spec.ts
 */
test.describe("Smoke", () => {
  test("home page loads", async ({ page }) => {
    await page.goto("/");
    await expect(page).toHaveTitle(/agentsfleet/i);
    await expect(page.getByRole("heading", { level: 1 })).toBeVisible();
  });

  test("brand favicon is wired and resolves", async ({ page }) => {
    await page.goto("/");
    await expect(page.locator('link[rel="icon"][type="image/svg+xml"]')).toHaveAttribute("href", "/favicon.svg");
    const res = await page.request.get("/favicon.svg");
    expect(res.status()).toBe(200);
    expect(res.headers()["content-type"]).toContain("image/svg+xml");
    expect(await res.text()).toContain("<svg");
  });

  test("brand meta description names agentsfleet", async ({ page }) => {
    await page.goto("/");
    const description = await page
      .locator('meta[name="description"]')
      .getAttribute("content");
    expect(description).toContain("agentsfleet");
  });

  test("pricing section renders inline on home", async ({ page }) => {
    await page.goto("/#pricing");
    await expect(page.getByTestId("pricing-block")).toBeVisible();
    await expect(page.getByTestId("pricing-cta-early-access")).toBeVisible();
    // pin test: approved pricing and direct provider-billing wording.
    await expect(page.getByTestId("pricing-block")).toContainText("If you bring your own model key, your provider bills model usage directly");
    await expect(page.getByTestId("pricing-block")).toContainText("Fleet runtime starts at $0.");
    await expect(page.getByTestId("pricing-block")).not.toContainText(/credit|\$25|start free|unlimited/i);
  });

  test("llms surfaces are generated and reachable", async ({ page }) => {
    const llms = await page.request.get("/llms.txt");
    expect(llms.status()).toBe(200);
    const llmsBody = await llms.text();
    expect(llmsBody).toContain("# agentsfleet");
    expect(llmsBody).toContain("## Product");
    expect(llmsBody).toContain("[OpenAPI](/openapi.json)");

    const llmsFull = await page.request.get("/llms-full.txt");
    expect(llmsFull.status()).toBe(200);
    const llmsFullBody = await llmsFull.text();
    expect(llmsFullBody).toContain("## How fleets work");
    expect(llmsFullBody).toContain(LLMS_FULL_INTRO);
  });

  test("fleets page loads", async ({ page }) => {
    await page.goto("/agents");
    await expect(page.getByRole("heading", { level: 1 })).toContainText(
      "Start a fleet from your terminal",
    );
  });

  test("privacy page loads", async ({ page }) => {
    await page.goto("/privacy");
    await expect(page.getByRole("heading", { level: 1 })).toContainText("Privacy Policy");
  });

  test("terms page loads", async ({ page }) => {
    await page.goto("/terms");
    await expect(page.getByRole("heading", { level: 1 })).toContainText("Terms of Service");
  });

  test("nav links are present on home", async ({ page }) => {
    await page.goto("/");
    const nav = page.getByRole("navigation", { name: /primary/i });
    await expect(nav.getByRole("link", { name: /^Product$/i })).toBeVisible();
    await expect(nav.getByRole("link", { name: /^Pricing$/i })).toBeVisible();
    await expect(nav.getByRole("link", { name: /^Examples$/ })).toBeVisible();
    await expect(nav.getByRole("link", { name: /^docs$/i })).toBeVisible();
    await expect(page.getByRole("link", { name: /^sign in$/i })).toHaveCount(0);
  });

  test("footer renders on all routes", async ({ page }) => {
    for (const route of ["/", "/agents", "/privacy", "/terms"]) {
      await page.goto(route);
      await page.waitForLoadState("domcontentloaded");
      await expect(page.getByRole("contentinfo")).toBeVisible({ timeout: 10_000 });
    }
  });

  test("Discord link uses canonical URL", async ({ page }) => {
    await page.goto("/");
    const discord = page.getByRole("contentinfo").getByRole("link", { name: /^discord$/i });
    await expect(discord).toHaveAttribute("href", "https://discord.gg/H9hH2nqQjh");
  });

  test("footer offers direct contact", async ({ page }) => {
    await page.goto("/");
    await expect(page.getByRole("contentinfo").getByRole("link", { name: /^contact$/i }))
      .toHaveAttribute("href", "mailto:agentsfleet@agentmail.to");
  });

  test("the example shows the result, source, and the access behind it", async ({ page }) => {
    await page.goto("/");
    const hero = page.getByRole("region", { name: "Give an agent a job it can keep doing." });
    await expect(hero.getByText("A fleet is an AI agent for a recurring job.")).toBeVisible();
    const demo = hero.getByRole("figure", { name: "Release watch example" });
    await expect(demo.getByText("Pull request #5 merged")).toBeVisible();
    await expect(demo.getByRole("link", { name: "View pull request" })).toHaveAttribute("href", "https://github.com/agentsfleet/linkwarden/pull/5");
    await expect(demo.getByRole("complementary")).toContainText("GitHub · Read only");
    const setup = demo.getByText(/approved read access/);
    await expect(setup).toBeHidden();
    await demo.getByText("How this ran").click();
    await expect(setup).toBeVisible();
  });

  test("the site follows the system theme without a reload", async ({ page }) => {
    await page.emulateMedia({ colorScheme: "dark" });
    await page.goto("/");
    await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
    await page.emulateMedia({ colorScheme: "light" });
    await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
  });

});

test.describe("Crawler view", () => {
  test.use({ javaScriptEnabled: false });
  test("the homepage explains the creation flow and exposes its answers without JavaScript", async ({ page }) => {
    await page.goto("/");
    await expect(page.getByRole("heading", { level: 1 })).toHaveText("Give an agent a job it can keep doing.");
    await expect(page.locator("strong").filter({ hasText: "A fleet is an AI agent for a recurring job." })).toBeVisible();
    const demo = page.getByRole("figure", { name: "Release watch example" });
    await expect(demo.getByText("Pull request #5 merged")).toBeVisible();
    await demo.getByText("How this ran").click();
    await expect(demo.getByText("The person who set up Release watch approved read access to this repository.")).toBeVisible();
    await expect(page.getByText("Your first message creates the fleet.", { exact: false }).first()).toBeVisible();
    const answers = await page.locator("#faq article").evaluateAll(items => items.map(item => ({
      question: item.querySelector("h3")!.innerText,
      answer: item.querySelector("p")!.innerText,
    })));
    const schema = JSON.parse((await page.locator('script[type="application/ld+json"]').textContent())!);
    const faq = schema["@graph"].find((entry: { "@type": string }) => entry["@type"] === "FAQPage");
    expect(answers.length).toBeGreaterThan(0);
    expect(faq.mainEntity.map((entry: { name: string; acceptedAnswer: { text: string } }) => ({
      question: entry.name, answer: entry.acceptedAnswer.text,
    }))).toEqual(answers);
  });
});

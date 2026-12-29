import { test, expect } from "@playwright/test";

test("the homepage presents recurring work and the waitlist", async ({ page }) => {
  await page.goto("/");
  await expect(page).toHaveTitle(/agentsfleet.*autonomous software factory/i);
  await expect(page.locator('meta[name="description"]')).toHaveAttribute("content", /Guffy coordinates your agents/);
  const hero = page.getByRole("region", { name: "Close the tab. Stay in the loop." });
  await expect(hero).toContainText("Your autonomous software factory");
  await expect(hero.getByRole("link", { name: "Try agentsfleet" })).toBeVisible();
  await expect(page.getByRole("link", { name: /terminal|example/i })).toHaveCount(0);
  const nav = page.getByRole("navigation", { name: "Main navigation" });
  await expect(nav.getByRole("link")).toHaveText(["How it works", "Security", "Use cases", "FAQ", "Docs"]);
});

test("the landing header matches both README wordmarks", async ({page}) => {
  await page.goto("/");
  const logo = page.getByTestId("brand-link");
  for (const [theme, signal, text] of [
    ["dark", "rgb(184, 240, 206)", "rgb(242, 240, 233)"],
    ["light", "rgb(6, 105, 94)", "rgb(20, 37, 31)"],
  ] as const) {
    await page.evaluate(value => { document.documentElement.dataset.theme = value; }, theme);
    await expect(logo.locator("svg path").first()).toHaveCSS("stroke", signal);
    await expect(logo.locator("svg circle")).toHaveCSS("fill", signal);
    await expect(logo).toHaveCSS("color", text);
  }
});

test("the brand, public API and both machine guides resolve", async ({ page }) => {
  await page.goto("/");
  await expect(page.locator('link[rel="icon"][type="image/svg+xml"]')).toHaveAttribute("href", "/favicon.svg");
  const icon = await page.request.get("/favicon.svg");
  expect(icon.headers()["content-type"]).toContain("image/svg+xml");
  expect(await icon.text()).toContain("<svg");
  const api = await page.request.get("/openapi.json");
  expect((await api.json()).paths["/v1/workspaces/{workspace_id}/fleets/{fleet_id}/messages"].get).toBeDefined();
  for (const route of ["/llms.txt", "/llms-full.txt"]) {
    const resource = await page.request.get(route);
    expect(resource.status()).toBe(200);
    expect(resource.headers()["content-type"]).toContain("text/plain");
    const text = await resource.text();
    expect(text).toContain("# agentsfleet");
    expect(text).toContain("The account owner connects apps and chooses what they can access.");
    expect(text).toContain("Choose what each connected app can do. Revoke access for one agent without interrupting the others.");
    expect(text).toContain("[Try agentsfleet](https://accounts.agentsfleet.net/waitlist)");
    expect(text).toContain("https://www.agentsfleet.net/agents");
    expect(text).not.toMatch(/\/examples/i);
    if (route === "/llms-full.txt") {
      expect(text).toContain("GET /v1/workspaces/{workspace_id}/fleets/{fleet_id}/memories");
      expect(text).toContain("curl -fsSL https://agentsfleet.dev | bash");
      expect(text).toContain("list_tenant_workspaces");
      expect(text).toContain("get_fleet_turn");
    } else {
      expect(text).not.toMatch(/terminal/i);
    }
  }
});

test("both legacy legal routes and the guide remain accessible", async ({ page }) => {
  for (const [url, title] of [["/agents","Talk to your fleet from your AI app"], ["/privacy","Privacy Policy"], ["/terms","Terms of Service"]]) {
    await page.goto(url);
    await expect(page.getByRole("heading", { level: 1 })).toHaveText(title);
    await expect(page.getByRole("contentinfo")).toBeVisible();
  }
});

test("the cost disclosure explains account billing and provider billing", async ({ page }) => {
  await page.goto("/#billing");
  await page.getByText("Where can I see costs?", { exact: true }).click();
  await expect(page.locator("#billing p")).toContainText("Usage");
  await expect(page.locator("#billing p")).toContainText("your provider bills you");
});

test.describe("Crawler view", () => {
  test.use({ javaScriptEnabled: false });

  test("a visitor or agent can read the whole page, summary answers, and handoff without JavaScript", async ({ page }) => {
    await page.goto("/");
    await expect(page.getByRole("heading", { level: 1 })).toHaveText("Close the tab. Stay in the loop.");
    await expect(page.locator('link[rel="alternate"][type="text/plain"]')).toHaveAttribute("href", "/llms.txt");
    const exchange = page.getByRole("figure", { name: "A job and its reply through the workspace API" });
    await expect(exchange).toContainText("Send a job");
    await expect(exchange).toContainText("Read the reply");
    const answers = await page.locator(".question-list details").evaluateAll(items => items.map(item => ({
      question: item.querySelector("summary")?.textContent,
      answer: item.querySelector("p")?.textContent,
    })));
    const schema = JSON.parse(await page.locator('script[type="application/ld+json"]').innerText());
    const faq = schema["@graph"].find((entry: { "@type": string }) => entry["@type"] === "FAQPage");
    expect(answers).toHaveLength(4);
    await expect(page.locator(".still")).toContainText("Watch confirmed recovery");
    await expect(page.locator(".demo-control")).toHaveCount(0);
    expect(faq.mainEntity.map((entry: { name: string; acceptedAnswer: { text: string } }) => ({
      question: entry.name, answer: entry.acceptedAnswer.text,
    }))).toEqual(answers);
  });
});
